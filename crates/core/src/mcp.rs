//! Code Mode MCP server (`search` + `execute` over Aether's `/api/v1` API).
//!
//! The JavaScript a client sends never runs in the Core: a deeply nested expression overflows
//! the interpreter's stack and a doubling string exhausts memory, and either would end the
//! whole server. It runs in the disposable worker process of the extensions (empty
//! environment, bounded memory, killed at the deadline), which can only ask the Core, over its
//! pipes, for API calls. The Core makes them with the client's own key and counts them.
use crate::{
    api_keys::{SCOPE_MCP, has_scope, resolve_bearer},
    auth::AuthState,
    extensions::{runtime, worker},
};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Method, Request, StatusCode, header},
    routing::post,
};
use boa_engine::{
    Context, JsArgs, JsError, JsObject, JsResult, JsString, JsValue, NativeFunction, Source,
    builtins::promise::PromiseState, js_string, object::ObjectInitializer, property::Attribute,
};
use http_body_util::BodyExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tower::ServiceExt;

const MAX_API_CALLS_PER_RUN: usize = 50;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;
const MAX_LOOP_ITERATIONS: u64 = 100_000;
const MAX_RECURSION_DEPTH: usize = 128;
const EXECUTE_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest script, and largest message on the worker's pipes (an API response is at most
/// `MAX_RESPONSE_BYTES`, a result several of them once pretty-printed).
const MAX_CODE_BYTES: usize = 256 * 1024;
const MAX_SANDBOX_FRAME: usize = 8 * 1024 * 1024;
/// Scripts running at once, all keys together: each one is a process.
const MAX_SANDBOXES: usize = 2;
/// Argument that makes the extension worker run one script instead of a Wasm module.
pub const SANDBOX_ARGUMENT: &str = "javascript";
/// Memory a script may use (Linux, the deployed platform; elsewhere only the deadline applies).
#[cfg(target_os = "linux")]
const SANDBOX_MEMORY_BYTES: u64 = 256 * 1024 * 1024;

static SANDBOXES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAX_SANDBOXES);

#[derive(Clone)]
pub struct McpState {
    pub auth: AuthState,
    pub api_router: Arc<OnceLock<Router>>,
}

pub fn router(auth: AuthState, api_router: Arc<OnceLock<Router>>) -> Router {
    let state = McpState { auth, api_router };
    Router::new()
        .route(
            "/mcp",
            post(handle_mcp)
                .get(method_not_allowed)
                .delete(delete_session),
        )
        .route(
            "/api/v1/mcp",
            post(handle_mcp)
                .get(method_not_allowed)
                .delete(delete_session),
        )
        .layer(tower_http::set_header::SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        ))
        .with_state(state)
}

async fn method_not_allowed() -> StatusCode {
    StatusCode::METHOD_NOT_ALLOWED
}

async fn delete_session() -> StatusCode {
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct JsonRpcRequest {
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    id: Option<Value>,
    method: String,
    #[serde(default)]
    params: Value,
}

fn rpc_ok(id: Value, result: Value) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        })),
    )
}

fn rpc_err(id: Value, code: i64, message: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::OK,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message,
            }
        })),
    )
}

async fn handle_mcp(
    State(state): State<McpState>,
    headers: HeaderMap,
    Json(req): Json<JsonRpcRequest>,
) -> Result<(StatusCode, Json<Value>), StatusCode> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;

    let resolved = resolve_bearer(&state.auth.store.pool, token).await?;
    if !has_scope(&resolved.scopes, SCOPE_MCP) {
        return Err(StatusCode::FORBIDDEN);
    }

    // Notifications have no id and expect 202 Accepted.
    let Some(id) = req.id else {
        return Ok((StatusCode::ACCEPTED, Json(json!({}))));
    };

    match req.method.as_str() {
        "initialize" => {
            let client_version = req
                .params
                .get("protocolVersion")
                .and_then(|v| v.as_str())
                .unwrap_or("2025-03-26");
            let protocol_version = match client_version {
                "2024-11-05" | "2025-03-26" | "2025-06-18" => client_version,
                _ => "2025-03-26",
            };
            Ok(rpc_ok(
                id,
                json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {
                        "tools": {
                            "listChanged": false
                        }
                    },
                    "serverInfo": {
                        "name": "aether-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "instructions": "Aether Code Mode MCP server. Use `search` to discover Aether `/api/v1/*` endpoints and schemas, then use `execute` to run JavaScript calling `aether.get(path, query?)`, `aether.post(path, body?)`, `aether.put(path, body?)`, `aether.patch(path, body?)`, `aether.delete(path, body?)`, or `aether.request(method, path, { query?, body? })`.\nCommon flows:\n- Search films/series: `aether.get('/api/v1/catalog', { q: 'title' })`\n- Search music tracks: `aether.get('/api/v1/music', { q: 'title or artist' })`\n- List connected devices (TV, phone, web, desktop): `aether.get('/api/v1/remote/devices')`\n- Play a film/episode on a device: `aether.post('/api/v1/remote/command', { to: deviceId, action: 'open', workId })`\n- Play a music track on a device: `aether.post('/api/v1/remote/command', { to: deviceId, action: 'open', trackId })`\n- Control playback: `aether.post('/api/v1/remote/command', { to: deviceId, action: 'play' | 'pause' | 'stop' | 'seek', position? })`"
                }),
            ))
        }
        "ping" => Ok(rpc_ok(id, json!({}))),
        "tools/list" => Ok(rpc_ok(
            id,
            json!({
                "tools": [
                    {
                        "name": "search",
                        "description": "Search Aether's REST API specification (/api/v1/*) to discover endpoints, parameters, and required scopes. Provide either `query` (keyword filter) or `code` (JavaScript running against the `spec` object, Cloudflare Code Mode style).",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "query": {
                                    "type": "string",
                                    "description": "Optional keyword or path fragment to filter endpoints (e.g. 'catalog', 'music', 'playlists', 'admin')."
                                },
                                "code": {
                                    "type": "string",
                                    "description": "Optional JavaScript snippet with `spec` in scope (e.g. `spec.endpoints.filter(e => e.tag === 'catalog')`)."
                                }
                            },
                            "additionalProperties": false
                        }
                    },
                    {
                        "name": "execute",
                        "description": "Execute JavaScript in a sandboxed runtime with `aether` authenticated as the API key's owner. Available: `aether.get(path, query?)`, `aether.post(path, body?)`, `aether.put(path, body?)`, `aether.patch(path, body?)`, `aether.delete(path, body?)`, `aether.request(method, path, { query?, body? })`, and `console.log(...)`. Only `/api/v1/*` paths are permitted.",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "code": {
                                    "type": "string",
                                    "description": "JavaScript code to execute. Use `return ...` or a final expression to return a JSON-serializable result."
                                }
                            },
                            "required": ["code"],
                            "additionalProperties": false
                        }
                    }
                ]
            }),
        )),
        "tools/call" => {
            let Some(name) = req.params.get("name").and_then(|v| v.as_str()) else {
                return Ok(rpc_err(id, -32602, "Missing tool name"));
            };
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match name {
                "search" => Ok(rpc_ok(id, run_search(&args).await)),
                "execute" => {
                    let Some(code) = args.get("code").and_then(|v| v.as_str()) else {
                        return Ok(rpc_err(id, -32602, "Missing required argument `code`"));
                    };
                    let Some(router) = state.api_router.get().cloned() else {
                        return Ok(rpc_ok(
                            id,
                            tool_error("Internal API dispatcher is not ready"),
                        ));
                    };
                    let origin_host = state
                        .auth
                        .origin()
                        .parse::<axum::http::Uri>()
                        .ok()
                        .and_then(|u| u.authority().map(|a| a.as_str().to_owned()))
                        .unwrap_or_else(|| "127.0.0.1".to_owned());
                    let api = LocalApi {
                        router,
                        bearer: token.to_owned(),
                        origin_host,
                    };
                    Ok(rpc_ok(id, sandboxed(Mode::Execute, code, Some(&api)).await))
                }
                _ => Ok(rpc_err(id, -32601, &format!("Unknown tool: {name}"))),
            }
        }
        other => Ok(rpc_err(id, -32601, &format!("Method not found: {other}"))),
    }
}

fn tool_ok(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "null".to_owned());
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false
    })
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

async fn run_search(args: &Value) -> Value {
    if let Some(code) = args.get("code").and_then(|v| v.as_str()) {
        let code = code.trim();
        if !code.is_empty() {
            return sandboxed(Mode::Search, code, None).await;
        }
    }
    let spec = api_spec();

    if let Some(query) = args.get("query").and_then(|v| v.as_str()) {
        let q = query.trim().to_ascii_lowercase();
        if !q.is_empty() {
            let matches: Vec<Value> = spec["endpoints"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|ep| ep.to_string().to_ascii_lowercase().contains(&q))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            return tool_ok(json!({
                "query": query,
                "count": matches.len(),
                "endpoints": matches
            }));
        }
    }

    // Default: compact summary of tags and endpoint counts.
    let mut tags: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    if let Some(arr) = spec["endpoints"].as_array() {
        for ep in arr {
            let tag = ep["tag"].as_str().unwrap_or("other").to_owned();
            *tags.entry(tag).or_insert(0) += 1;
        }
    }
    tool_ok(json!({
        "service": "Aether",
        "basePath": "/api/v1",
        "tags": tags,
        "hint": "Pass `query` (e.g. 'catalog') or `code` (e.g. `spec.endpoints.filter(e => e.tag === 'catalog')`) to inspect endpoints."
    }))
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Search,
    Execute,
}

/// First frame, Core to worker.
#[derive(Serialize, Deserialize)]
struct Job {
    mode: Mode,
    code: String,
}

#[derive(Serialize, Deserialize)]
struct ApiCall {
    method: String,
    path: String,
    query: Option<Value>,
    body: Option<Value>,
}

/// Worker to Core. Each `Call` is answered by one `Result<Value, String>` frame.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FromSandbox {
    Call(ApiCall),
    /// The tool result, ready for the client.
    Finished(Value),
}

/// Runs one script in its own process and serves the API calls it asks for.
async fn sandboxed(mode: Mode, code: &str, api: Option<&LocalApi>) -> Value {
    if code.len() > MAX_CODE_BYTES {
        return tool_error("Script too large");
    }
    let job = Job {
        mode,
        code: code.to_owned(),
    };
    let run = async {
        let _slot = SANDBOXES.acquire().await.ok()?;
        serve_sandbox(&job, api).await
    };
    match tokio::time::timeout(EXECUTE_TIMEOUT, run).await {
        Ok(Some(result)) => result,
        Ok(None) => tool_error("Sandbox stopped: the script exceeded its limits"),
        Err(_) => tool_error("Execution timed out after 10s"),
    }
}

/// `None` when the worker could not start or died; dropping it kills the process.
async fn serve_sandbox(job: &Job, api: Option<&LocalApi>) -> Option<Value> {
    let mut child = worker::spawn_with(&[SANDBOX_ARGUMENT])?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = child.stdout.take()?;
    let job = serde_json::to_vec(job).ok()?;
    worker::write_frame(&mut stdin, &job).await.ok()?;
    let mut calls = 0;
    loop {
        let frame = worker::read_bounded(&mut stdout, MAX_SANDBOX_FRAME)
            .await
            .ok()?;
        let call = match serde_json::from_slice(&frame).ok()? {
            FromSandbox::Finished(result) => return Some(result),
            FromSandbox::Call(call) => call,
        };
        calls += 1;
        let answer = match api {
            _ if calls > MAX_API_CALLS_PER_RUN => {
                Err("API call limit (50) exceeded in single execute call".to_owned())
            }
            Some(api) => api.call(call).await,
            None => Err("API calls are not available here".to_owned()),
        };
        let answer = serde_json::to_vec(&answer).ok()?;
        worker::write_frame(&mut stdin, &answer).await.ok()?;
    }
}

/// The worker process: one script read from standard input, its result on standard output.
pub fn sandbox_main() -> Result<(), &'static str> {
    limit_memory()?;
    let job: Job = runtime::read_frame(&mut std::io::stdin().lock(), MAX_SANDBOX_FRAME)?;
    let result = match job.mode {
        Mode::Search => match eval_search_js(&job.code, &api_spec()) {
            Ok(value) => tool_ok(value),
            Err(error) => tool_error(&error),
        },
        Mode::Execute => run_execute(&job.code),
    };
    runtime::write_frame(
        &mut std::io::stdout().lock(),
        &FromSandbox::Finished(result),
    )
}

#[cfg(target_os = "linux")]
fn limit_memory() -> Result<(), &'static str> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let limit = Rlimit {
        current: Some(SANDBOX_MEMORY_BYTES),
        maximum: Some(SANDBOX_MEMORY_BYTES),
    };
    setrlimit(Resource::Data, limit).map_err(|_| "memory_limit")
}
#[cfg(not(target_os = "linux"))]
fn limit_memory() -> Result<(), &'static str> {
    Ok(())
}

/// Asks the Core for one API call and waits for its answer.
fn ask_core(call: ApiCall) -> Result<Value, String> {
    runtime::write_frame(&mut std::io::stdout().lock(), &FromSandbox::Call(call))?;
    runtime::read_frame::<Result<Value, String>>(&mut std::io::stdin().lock(), MAX_SANDBOX_FRAME)?
}

fn new_sandbox_context() -> Context {
    let mut context = Context::default();
    context
        .runtime_limits_mut()
        .set_loop_iteration_limit(MAX_LOOP_ITERATIONS);
    context
        .runtime_limits_mut()
        .set_recursion_limit(MAX_RECURSION_DEPTH);
    context
}

fn eval_js_snippet(context: &mut Context, code: &str) -> Result<JsValue, String> {
    let trimmed = code.trim();
    let wrapped;
    let source_str = if trimmed.starts_with("async ") && !trimmed.contains('\n') {
        // e.g. `async () => { ... }`
        wrapped =
            format!("(async function() {{\n\"use strict\";\nreturn await ({trimmed})();\n}})()");
        wrapped.as_str()
    } else if trimmed.contains("return ")
        || trimmed.contains("return;")
        || trimmed.contains("await ")
    {
        wrapped = format!("(async function() {{\n\"use strict\";\n{trimmed}\n}})()");
        wrapped.as_str()
    } else {
        trimmed
    };
    let val = context
        .eval(Source::from_bytes(source_str.as_bytes()))
        .map_err(|e| format!("JS error: {e}"))?;
    let _ = context.run_jobs();
    if let Some(promise) = val.as_promise() {
        match promise.state() {
            PromiseState::Fulfilled(v) => Ok(v),
            PromiseState::Rejected(err) => {
                let msg = err
                    .to_string(context)
                    .map(|s| s.to_std_string_escaped())
                    .unwrap_or_else(|_| "Promise rejected".to_owned());
                Err(format!("JS error: {msg}"))
            }
            PromiseState::Pending => Err("JS error: unresolved async promise".to_owned()),
        }
    } else {
        Ok(val)
    }
}

fn js_to_json(val: &JsValue, context: &mut Context) -> Result<Value, String> {
    if val.is_undefined() || val.is_null() {
        return Ok(Value::Null);
    }
    val.to_json(context)
        .map_err(|e| format!("Failed to serialize JS value to JSON: {e}"))?
        .ok_or_else(|| "Result is not JSON-serializable".to_owned())
}

fn json_to_js(val: &Value, context: &mut Context) -> JsResult<JsValue> {
    JsValue::from_json(val, context)
}

fn eval_search_js(code: &str, spec: &Value) -> Result<Value, String> {
    let mut context = new_sandbox_context();
    let spec_js = json_to_js(spec, &mut context).map_err(|e| e.to_string())?;
    context
        .register_global_property(js_string!("spec"), spec_js, Attribute::READONLY)
        .map_err(|e| e.to_string())?;

    let result = eval_js_snippet(&mut context, code)?;
    js_to_json(&result, &mut context)
}

fn run_execute(code: &str) -> Value {
    let mut context = new_sandbox_context();
    let logs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    // Register console.{log,warn,error}
    let logs_log = logs.clone();
    let log_fn = unsafe {
        NativeFunction::from_closure(move |_this, args, ctx| {
            let parts: Vec<String> = args
                .iter()
                .map(|a| {
                    a.to_string(ctx)
                        .map(|s| s.to_std_string_escaped())
                        .unwrap_or_else(|_| "<unprintable>".to_owned())
                })
                .collect();
            let mut guard = logs_log.borrow_mut();
            if guard.len() < 100 {
                guard.push(parts.join(" "));
            }
            Ok(JsValue::undefined())
        })
    };
    let console_obj = ObjectInitializer::new(&mut context)
        .function(log_fn.clone(), js_string!("log"), 0)
        .function(log_fn.clone(), js_string!("warn"), 0)
        .function(log_fn, js_string!("error"), 0)
        .build();
    if let Err(e) =
        context.register_global_property(js_string!("console"), console_obj, Attribute::READONLY)
    {
        return tool_error(&format!("Failed to initialize console: {e}"));
    }

    // Register aether.{request,get,post,put,patch,delete}
    let request_fn = unsafe {
        NativeFunction::from_closure(|_this, args, ctx| {
            let method_str = args
                .get_or_undefined(0)
                .to_string(ctx)?
                .to_std_string_escaped()
                .to_ascii_uppercase();
            let path_str = args
                .get_or_undefined(1)
                .to_string(ctx)?
                .to_std_string_escaped();
            let opts = args.get_or_undefined(2);

            let (query_val, body_val) = if let Some(obj) = opts.as_object() {
                let q = obj.get(js_string!("query"), ctx)?;
                let b = obj.get(js_string!("body"), ctx)?;
                let q_json = if q.is_undefined() || q.is_null() {
                    None
                } else {
                    q.to_json(ctx)?
                };
                let b_json = if b.is_undefined() || b.is_null() {
                    None
                } else {
                    b.to_json(ctx)?
                };
                (q_json, b_json)
            } else {
                (None, None)
            };

            let resp_json = ask_core(ApiCall {
                method: method_str,
                path: path_str,
                query: query_val,
                body: body_val,
            })
            .map_err(|msg| JsError::from_opaque(JsValue::from(JsString::from(msg))))?;

            json_to_js(&resp_json, ctx)
        })
    };

    let aether_obj = build_aether_client(&mut context, request_fn);
    if let Err(e) =
        context.register_global_property(js_string!("aether"), aether_obj, Attribute::READONLY)
    {
        return tool_error(&format!("Failed to initialize aether client: {e}"));
    }

    match eval_js_snippet(&mut context, code) {
        Ok(val) => match js_to_json(&val, &mut context) {
            Ok(result_json) => {
                let captured_logs = logs.borrow().clone();
                if captured_logs.is_empty() {
                    tool_ok(result_json)
                } else {
                    tool_ok(json!({
                        "result": result_json,
                        "logs": captured_logs
                    }))
                }
            }
            Err(err) => tool_error(&err),
        },
        Err(err) => {
            let captured_logs = logs.borrow().clone();
            if captured_logs.is_empty() {
                tool_error(&err)
            } else {
                tool_error(&format!("{err}\nLogs:\n{}", captured_logs.join("\n")))
            }
        }
    }
}

fn build_aether_client(context: &mut Context, request_fn: NativeFunction) -> JsObject {
    let req_obj = request_fn.to_js_function(context.realm());
    let helper = |method: &'static str, ctx: &mut Context| {
        let req_fn = req_obj.clone();
        let is_get_or_delete = method == "GET" || method == "DELETE";
        unsafe {
            NativeFunction::from_closure(move |_this, args, c| {
                let path = args.get_or_undefined(0).clone();
                let second = args.get_or_undefined(1).clone();
                let mut opts = ObjectInitializer::new(c);
                let opts_val = if second.is_undefined() || second.is_null() {
                    JsValue::undefined()
                } else if is_get_or_delete {
                    opts.property(js_string!("query"), second, Attribute::all())
                        .build()
                        .into()
                } else {
                    opts.property(js_string!("body"), second, Attribute::all())
                        .build()
                        .into()
                };
                req_fn.call(
                    &JsValue::undefined(),
                    &[JsValue::from(js_string!(method)), path, opts_val],
                    c,
                )
            })
        }
        .to_js_function(ctx.realm())
    };

    let get_fn = helper("GET", context);
    let post_fn = helper("POST", context);
    let put_fn = helper("PUT", context);
    let patch_fn = helper("PATCH", context);
    let delete_fn = helper("DELETE", context);

    ObjectInitializer::new(context)
        .property(js_string!("request"), req_obj, Attribute::READONLY)
        .property(js_string!("get"), get_fn, Attribute::READONLY)
        .property(js_string!("post"), post_fn, Attribute::READONLY)
        .property(js_string!("put"), put_fn, Attribute::READONLY)
        .property(js_string!("patch"), patch_fn, Attribute::READONLY)
        .property(js_string!("delete"), delete_fn, Attribute::READONLY)
        .build()
}

/// This server's own API, called with the client's key: its scopes and its owner's rights apply.
struct LocalApi {
    router: Router,
    bearer: String,
    origin_host: String,
}

impl LocalApi {
    async fn call(&self, call: ApiCall) -> Result<Value, String> {
        let ApiCall {
            method,
            path,
            query,
            body,
        } = call;
        if !path.starts_with("/api/v1/") || path.starts_with("/api/v1/mcp") || path.contains("..") {
            return Err("Only /api/v1/* paths (excluding /api/v1/mcp) are allowed".to_owned());
        }
        let http_method = Method::from_bytes(method.as_bytes())
            .map_err(|_| format!("Invalid HTTP method: {method}"))?;

        let mut uri = path;
        if let Some(Value::Object(map)) = query {
            let mut pairs = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in map {
                match v {
                    Value::Null => {}
                    Value::String(s) => {
                        pairs.append_pair(&k, &s);
                    }
                    Value::Number(n) => {
                        pairs.append_pair(&k, &n.to_string());
                    }
                    Value::Bool(b) => {
                        pairs.append_pair(&k, if b { "true" } else { "false" });
                    }
                    other => {
                        pairs.append_pair(&k, &other.to_string());
                    }
                }
            }
            let qs = pairs.finish();
            if !qs.is_empty() {
                uri.push(if uri.contains('?') { '&' } else { '?' });
                uri.push_str(&qs);
            }
        }

        let mut builder = Request::builder()
            .method(http_method)
            .uri(&uri)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.bearer))
            .header(header::HOST, &self.origin_host);

        let req_body = if let Some(b) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(serde_json::to_vec(&b).map_err(|e| e.to_string())?)
        } else {
            Body::empty()
        };

        let req = builder.body(req_body).map_err(|e| e.to_string())?;
        let response = self
            .router
            .clone()
            .oneshot(req)
            .await
            .map_err(|e| format!("Router dispatch error: {e}"))?;
        let status = response.status();
        // Stops reading at the limit: the path may name a whole film.
        let bytes = http_body_util::Limited::new(response.into_body(), MAX_RESPONSE_BYTES)
            .collect()
            .await
            .map_err(|e| {
                if e.is::<http_body_util::LengthLimitError>() {
                    format!("Response exceeded {MAX_RESPONSE_BYTES} bytes limit")
                } else {
                    format!("Response read error: {e}")
                }
            })?
            .to_bytes();

        let data = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice::<Value>(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };

        Ok(json!({
            "status": status.as_u16(),
            "ok": status.is_success(),
            "data": data
        }))
    }
}

fn api_spec() -> Value {
    let endpoints = vec![
        json!({ "tag": "auth", "method": "GET", "path": "/api/v1/auth/me", "summary": "Get current authenticated user info", "scope": "api:read" }),
        json!({ "tag": "server", "method": "GET", "path": "/api/v1/server", "summary": "Get server presentation info", "scope": "api:read" }),
        json!({ "tag": "libraries", "method": "GET", "path": "/api/v1/libraries", "summary": "List libraries accessible to the user", "scope": "api:read" }),
        json!({ "tag": "catalog", "method": "GET", "path": "/api/v1/catalog", "summary": "List/search works in catalog", "query": ["q", "kind", "libraryId", "genre", "year", "person", "offset", "limit"], "scope": "api:read" }),
        json!({ "tag": "catalog", "method": "GET", "path": "/api/v1/catalog/{id}", "summary": "Get work details (metadata, assets, episodes, credits)", "scope": "api:read" }),
        json!({ "tag": "catalog", "method": "GET", "path": "/api/v1/media/{id}", "summary": "Get media playback descriptor", "scope": "api:read" }),
        json!({ "tag": "catalog", "method": "GET", "path": "/api/v1/assets/{id}/details", "summary": "Get asset technical details (streams, codecs, chapters)", "scope": "api:read" }),
        json!({ "tag": "catalog", "method": "GET", "path": "/api/v1/works/{work}/images", "summary": "List images for a work", "scope": "api:read" }),
        json!({ "tag": "integrations", "method": "GET", "path": "/api/v1/integrations/catalog", "summary": "Paginated catalog export for API keys", "query": ["offset", "limit"], "scope": "catalog:read" }),
        json!({ "tag": "music", "method": "GET", "path": "/api/v1/music", "summary": "List/search music tracks", "query": ["q", "album", "artist", "library", "favorite", "seed", "offset", "limit"], "scope": "api:read" }),
        json!({ "tag": "music", "method": "GET", "path": "/api/v1/music/albums", "summary": "List music albums", "query": ["q", "libraryId", "offset", "limit"], "scope": "api:read" }),
        json!({ "tag": "music", "method": "GET", "path": "/api/v1/music/artists", "summary": "List music artists", "query": ["q", "libraryId", "offset", "limit"], "scope": "api:read" }),
        json!({ "tag": "music", "method": "GET", "path": "/api/v1/music/tracks/{id}", "summary": "Get music track details", "scope": "api:read" }),
        json!({ "tag": "remote", "method": "GET", "path": "/api/v1/remote/devices", "summary": "List connected devices (TV, phone, web, desktop) and what they are playing", "scope": "api:read" }),
        json!({ "tag": "remote", "method": "POST", "path": "/api/v1/remote/command", "summary": "Send a remote playback command to a connected device", "body": ["to", "action (play|pause|seek|stop|open)", "workId?", "trackId?", "position?", "fromName?"], "scope": "api:write" }),
        json!({ "tag": "playlists", "method": "GET", "path": "/api/v1/playlists", "summary": "List user playlists", "scope": "api:read" }),
        json!({ "tag": "playlists", "method": "POST", "path": "/api/v1/playlists", "summary": "Create a playlist", "body": ["name", "description"], "scope": "api:write" }),
        json!({ "tag": "playlists", "method": "GET", "path": "/api/v1/playlists/{id}", "summary": "Get playlist items", "scope": "api:read" }),
        json!({ "tag": "playlists", "method": "POST", "path": "/api/v1/playlists/{id}/items", "summary": "Add items to a playlist", "scope": "api:write" }),
        json!({ "tag": "playlists", "method": "DELETE", "path": "/api/v1/playlists/{id}", "summary": "Delete a playlist", "scope": "api:write" }),
        json!({ "tag": "lists", "method": "GET", "path": "/api/v1/lists", "summary": "List user collections / watchlists", "scope": "api:read" }),
        json!({ "tag": "lists", "method": "POST", "path": "/api/v1/lists", "summary": "Create a list", "scope": "api:write" }),
        json!({ "tag": "lists", "method": "GET", "path": "/api/v1/lists/{id}", "summary": "Get list details", "scope": "api:read" }),
        json!({ "tag": "lists", "method": "DELETE", "path": "/api/v1/lists/{id}", "summary": "Delete a list", "scope": "api:write" }),
        json!({ "tag": "progress", "method": "GET", "path": "/api/v1/progress", "summary": "List playback progress / continue watching", "scope": "api:read" }),
        json!({ "tag": "progress", "method": "GET", "path": "/api/v1/progress/{work}", "summary": "Get playback progress for a work", "scope": "api:read" }),
        json!({ "tag": "progress", "method": "PUT", "path": "/api/v1/progress/{work}", "summary": "Update playback progress", "body": ["positionSeconds", "durationSeconds", "completed"], "scope": "api:write" }),
        json!({ "tag": "feedback", "method": "GET", "path": "/api/v1/feedback/{work}", "summary": "Get user rating/favorite feedback for a work", "scope": "api:read" }),
        json!({ "tag": "feedback", "method": "PUT", "path": "/api/v1/feedback/{work}", "summary": "Set user rating/favorite feedback for a work", "scope": "api:write" }),
        json!({ "tag": "recommendations", "method": "GET", "path": "/api/v1/account/recommendations", "summary": "Get personalized recommendations", "scope": "api:read" }),
        json!({ "tag": "notifications", "method": "GET", "path": "/api/v1/notifications", "summary": "List user notifications", "scope": "api:read" }),
        json!({ "tag": "profiles", "method": "GET", "path": "/api/v1/account/profiles", "summary": "List account profiles", "scope": "api:read" }),
        json!({ "tag": "preferences", "method": "GET", "path": "/api/v1/preferences", "summary": "Get user preferences", "scope": "api:read" }),
        json!({ "tag": "preferences", "method": "PUT", "path": "/api/v1/preferences", "summary": "Update user preferences", "scope": "api:write" }),
        json!({ "tag": "requests", "method": "GET", "path": "/api/v1/requests", "summary": "List media acquisition requests", "scope": "api:read" }),
        json!({ "tag": "requests", "method": "GET", "path": "/api/v1/requests/search", "summary": "Search external providers for media requests", "query": ["q", "kind"], "scope": "api:read" }),
        json!({ "tag": "requests", "method": "POST", "path": "/api/v1/requests", "summary": "Create a media acquisition request", "scope": "api:write" }),
        json!({ "tag": "reports", "method": "GET", "path": "/api/v1/reports", "summary": "List media issue reports", "scope": "api:read" }),
        json!({ "tag": "reports", "method": "POST", "path": "/api/v1/reports", "summary": "Create a media issue report", "scope": "api:write" }),
        json!({ "tag": "statistics", "method": "GET", "path": "/api/v1/playback/statistics", "summary": "Get user playback statistics", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/libraries", "summary": "List all libraries (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "POST", "path": "/api/v1/admin/libraries/{id}/scan", "summary": "Start library scan (admin)", "scope": "api:write" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/users", "summary": "List users (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/groups", "summary": "List user groups (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/settings", "summary": "Get server settings (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "PUT", "path": "/api/v1/admin/settings", "summary": "Update server settings (admin)", "scope": "api:write" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/tasks/jobs", "summary": "List background task jobs (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "POST", "path": "/api/v1/admin/tasks/jobs", "summary": "Start a background task job (admin)", "scope": "api:write" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/tasks/schedules", "summary": "List scheduled tasks (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/activity", "summary": "Get live playback/transcode activity (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/statistics", "summary": "Get server-wide statistics (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/logs", "summary": "Get recent server logs (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/backups", "summary": "List backups (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/extensions", "summary": "List installed extensions (admin)", "scope": "api:read" }),
        json!({ "tag": "admin", "method": "GET", "path": "/api/v1/admin/api-keys", "summary": "List API keys (admin)", "scope": "api:read" }),
    ];
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Aether Media Server API",
            "version": "1.0.0"
        },
        "endpoints": endpoints
    })
}
