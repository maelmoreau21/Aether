//! Import-controlled Wasm execution with brokered HTTP capability and quotas.
//! Only invoked in the disposable worker process.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use media_extension_sdk::{
    ExtensionRequest, ExtensionResponse, HostHttpError, HostHttpRequest, HostHttpResponse,
    MAX_JSON, MAX_MODULE,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::Duration;
use wasmi::{
    Caller, Config, EnforcedLimits, Engine, Extern, Linker, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

pub const DEFAULT_MAX_HTTP_REQUESTS: usize = 10;
pub const DEFAULT_MAX_RESPONSE_SIZE: usize = 2_097_152; // 2 MiB
/// CPU budget added for every byte of an HTTP response handed to the guest. Bodies cross the
/// broker as JSON byte arrays, which cost an optimized guest about 1 100 units per byte to read:
/// a fixed budget made every long series fail, at every retry. The request count, the response
/// size and [`INVOCATION_TIMEOUT_SECS`] still bound the whole run.
const FUEL_PER_RESPONSE_BYTE: u64 = 1_500;
pub const DEFAULT_HTTP_TIMEOUT_SECS: u64 = 6;
// Ten bounded HTTP requests plus compilation/serialization, below the Web request deadline.
pub const INVOCATION_TIMEOUT_SECS: u64 = 65;

/// Process-wide admission, shared by Web calls and durable background jobs.
/// No in-memory waiting queue: a rejected durable task must retain its lease/retry
/// policy in the database. Each admitted invocation still uses its own worker.
pub const MAX_CONCURRENT_EXECUTIONS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionClass {
    Interactive,
    Background,
}

pub struct ExecutionAdmission {
    active: std::sync::Mutex<BTreeMap<String, ExecutionClass>>,
    capacity: usize,
}

pub struct ExecutionPermit<'a> {
    admission: &'a ExecutionAdmission,
    extension_id: String,
}

impl ExecutionAdmission {
    pub fn new(capacity: usize) -> Self {
        Self {
            active: std::sync::Mutex::new(BTreeMap::new()),
            capacity: capacity.clamp(2, 16),
        }
    }

    /// One invocation per extension and one slot reserved for interactive work.
    /// The lock protects only this bounded map, never I/O or Wasm execution.
    pub fn try_acquire(
        &self,
        extension_id: &str,
        class: ExecutionClass,
    ) -> Option<ExecutionPermit<'_>> {
        let mut active = self.active.lock().ok()?;
        let background = active
            .values()
            .filter(|&&value| value == ExecutionClass::Background)
            .count();
        if active.len() >= self.capacity
            || active.contains_key(extension_id)
            || (class == ExecutionClass::Background && background >= self.capacity - 1)
        {
            return None;
        }
        active.insert(extension_id.to_owned(), class);
        Some(ExecutionPermit {
            admission: self,
            extension_id: extension_id.to_owned(),
        })
    }
}

impl Drop for ExecutionPermit<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.admission.active.lock() {
            active.remove(&self.extension_id);
        }
    }
}

static EXECUTION_ADMISSION: std::sync::LazyLock<ExecutionAdmission> =
    std::sync::LazyLock::new(|| ExecutionAdmission::new(MAX_CONCURRENT_EXECUTIONS));

pub fn try_acquire_execution(
    extension_id: &str,
    class: ExecutionClass,
) -> Option<ExecutionPermit<'static>> {
    EXECUTION_ADMISSION.try_acquire(extension_id, class)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Invocation {
    pub wasm: String,
    pub input: ExtensionRequest,
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default)]
    pub auth_headers: BTreeMap<String, String>,
}

impl Invocation {
    pub fn new(wasm: String, input: ExtensionRequest) -> Self {
        Self {
            wasm,
            input,
            allowed_hosts: Vec::new(),
            auth_headers: BTreeMap::new(),
        }
    }
}

pub struct HostState {
    pub limits: StoreLimits,
    pub allowed_hosts: Vec<String>,
    pub auth_headers: BTreeMap<String, String>,
    pub http_count: usize,
    pub max_http_requests: usize,
    pub max_response_size: usize,
    pub last_http_at: Option<std::time::Instant>,
    pub retry_after_seconds: Option<u64>,
}

/// RFC HTTP dates and delta-seconds; malformed/missing values use bounded backoff.
pub fn provider_retry_after(value: Option<&str>, now: std::time::SystemTime) -> u64 {
    let seconds = value.and_then(|value| {
        value.trim().parse::<u64>().ok().or_else(|| {
            httpdate::parse_http_date(value).ok().map(|date| {
                date.duration_since(now)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_add(1)
            })
        })
    });
    seconds.unwrap_or(30).clamp(1, 86_400)
}

/// Same rule as every other outbound fetch: only global unicast is reachable. A denylist let
/// IPv6 forms that embed an IPv4 address through (NAT64 `64:ff9b::/96`, 6to4 `2002::/16`,
/// Teredo, IPv4-compatible `::a.b.c.d`), which reach the local network on some hosts.
pub(crate) fn is_forbidden_ip(ip: IpAddr) -> bool {
    !crate::extensions::repositories::public_ip(ip)
}

pub fn execute_host_http(
    state: &mut HostState,
    req: HostHttpRequest,
) -> Result<HostHttpResponse, HostHttpError> {
    #[cfg(test)]
    if let Some((url, body)) = TEST_HTTP_SEQUENCE.with(|v| {
        v.borrow_mut().as_mut().map(|queue| {
            queue
                .pop_front()
                .expect("unexpected HTTP request in offline guest test")
        })
    }) {
        assert_eq!(
            req.url, url,
            "offline guest requested an unexpected endpoint"
        );
        assert!(body.len() <= DEFAULT_MAX_RESPONSE_SIZE);
        return Ok(HostHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body,
        });
    }
    #[cfg(test)]
    if let Some(body) = TEST_HTTP_BODY.with(|v| v.borrow_mut().take()) {
        return Ok(HostHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body,
        });
    }

    if state.retry_after_seconds.is_some() {
        return Err(HostHttpError {
            code: "provider_rate_limited".into(),
            message: "Provider cooldown requires a durable retry".into(),
        });
    }
    if state.http_count >= state.max_http_requests {
        return Err(HostHttpError {
            code: "quota_exceeded".into(),
            message: format!(
                "Maximum {} HTTP requests per invocation exceeded",
                state.max_http_requests
            ),
        });
    }
    state.http_count += 1;

    let parsed_url = url::Url::parse(&req.url).map_err(|e| HostHttpError {
        code: "invalid_url".into(),
        message: e.to_string(),
    })?;

    if parsed_url.scheme() != "https" {
        return Err(HostHttpError {
            code: "scheme_forbidden".into(),
            message: "Only HTTPS URLs are permitted".into(),
        });
    }

    let host = parsed_url.host_str().ok_or_else(|| HostHttpError {
        code: "missing_host".into(),
        message: "URL lacks a valid hostname".into(),
    })?;

    // Check SSRF protection against private IP / loopback
    if let Ok(ip) = host.parse::<IpAddr>()
        && is_forbidden_ip(ip)
    {
        return Err(HostHttpError {
            code: "host_forbidden".into(),
            message: "Private IP and loopback addresses are forbidden".into(),
        });
    }
    if host.eq_ignore_ascii_case("localhost") {
        return Err(HostHttpError {
            code: "host_forbidden".into(),
            message: "Localhost access is forbidden".into(),
        });
    }

    // Check allowlist
    let is_allowed = state
        .allowed_hosts
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed));
    if !is_allowed {
        return Err(HostHttpError {
            code: "domain_not_allowed".into(),
            message: format!(
                "Host '{}' is not in allowed domains for this extension",
                host
            ),
        });
    }

    if !parsed_url.username().is_empty()
        || parsed_url.password().is_some()
        || parsed_url.port_or_known_default() != Some(443)
    {
        return Err(HostHttpError {
            code: "invalid_url".into(),
            message: "HTTPS on port 443 without URL credentials is required".into(),
        });
    }
    let host = host.to_owned();
    let timeout_secs = req
        .timeout_secs
        .map(|s| (s as u64).min(DEFAULT_HTTP_TIMEOUT_SECS))
        .unwrap_or(DEFAULT_HTTP_TIMEOUT_SECS);

    // Perform request synchronously using a lightweight tokio runtime handle
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| HostHttpError {
            code: "runtime_error".into(),
            message: e.to_string(),
        })?;

    let max_resp = state.max_response_size;
    let auth_headers = state.auth_headers.clone();

    if let Some(previous) = state.last_http_at {
        std::thread::sleep(Duration::from_secs(1).saturating_sub(previous.elapsed()));
    }
    let result: Result<HostHttpResponse, HostHttpError> = rt.block_on(async move {
        let addresses: Vec<_> = tokio::time::timeout(
            Duration::from_secs(timeout_secs),
            tokio::net::lookup_host((host.as_str(), 443)),
        )
        .await
        .map_err(|_| HostHttpError {
            code: "dns_timeout".into(),
            message: "DNS lookup timed out".into(),
        })?
        .map_err(|_| HostHttpError {
            code: "dns_error".into(),
            message: "DNS lookup failed".into(),
        })?
        .collect();
        if addresses.is_empty() || addresses.iter().any(|a| is_forbidden_ip(a.ip())) {
            return Err(HostHttpError {
                code: "host_forbidden".into(),
                message: "Non-public address denied".into(),
            });
        }
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(&host, &addresses)
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| HostHttpError {
                code: "client_error".into(),
                message: e.to_string(),
            })?;

        let mut builder = match req.method.to_uppercase().as_str() {
            "GET" => client.get(parsed_url),
            "POST" => client.post(parsed_url),
            "PUT" => client.put(parsed_url),
            "DELETE" => client.delete(parsed_url),
            _ => {
                return Err(HostHttpError {
                    code: "method_unsupported".into(),
                    message: format!("Method {} not supported", req.method),
                });
            }
        };

        // Add user-supplied headers
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }

        // Inject host-protected authentication headers
        for (k, v) in auth_headers {
            builder = builder.header(k, v);
        }

        if let Some(body) = req.body {
            builder = builder.body(body);
        }

        let mut response = builder.send().await.map_err(|e| HostHttpError {
            code: "network_error".into(),
            message: e.to_string(),
        })?;

        let status = response.status().as_u16();
        let mut resp_headers = BTreeMap::new();
        for (k, v) in response.headers() {
            if let Ok(v_str) = v.to_str() {
                resp_headers.insert(k.as_str().to_string(), v_str.to_string());
            }
        }

        if matches!(status, 429 | 503) {
            return Ok(HostHttpResponse {
                status,
                headers: resp_headers,
                body: Vec::new(),
            });
        }

        let mut body_bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| HostHttpError {
            code: "read_error".into(),
            message: "Response read failed".into(),
        })? {
            if body_bytes.len() + chunk.len() > max_resp {
                return Err(HostHttpError {
                    code: "response_too_large".into(),
                    message: "Response exceeds quota".into(),
                });
            }
            body_bytes.extend_from_slice(&chunk);
        }

        Ok(HostHttpResponse {
            status,
            headers: resp_headers,
            body: body_bytes.to_vec(),
        })
    });
    state.last_http_at = Some(std::time::Instant::now());
    if let Ok(response) = &result
        && matches!(response.status, 429 | 503)
    {
        state.retry_after_seconds = Some(provider_retry_after(
            response.headers.get("retry-after").map(String::as_str),
            std::time::SystemTime::now(),
        ));
    }
    result
}

fn write_host_result_to_guest<T: Serialize>(caller: &mut Caller<'_, HostState>, result: T) -> u64 {
    let Ok(bytes) = serde_json::to_vec(&result) else {
        return 0;
    };
    // HTTP bodies serialize as JSON byte arrays (up to four bytes per input byte).
    if bytes.len() > DEFAULT_MAX_RESPONSE_SIZE * 4 + 8192 {
        return 0;
    }
    let Some(Extern::Func(alloc_func)) = caller.get_export("media_alloc") else {
        return 0;
    };
    let Ok(alloc_typed) = alloc_func.typed::<u32, u32>(&caller) else {
        return 0;
    };
    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
        return 0;
    };
    let ptr = match alloc_typed.call(&mut *caller, bytes.len() as u32) {
        Ok(ptr) if ptr != 0 => ptr,
        _ => {
            // Older guests cap `media_alloc` at MAX_JSON (64 KiB) or MAX_INPUT_JSON (256 KiB),
            // which is smaller than a JSON-encoded HostHttpResponse body. Append dedicated
            // pages at the end of linear memory (still bounded by StoreLimits 64 MiB) instead
            // of writing at address 0 and corrupting guest stack/static data.
            let pages = (bytes.len() as u64).div_ceil(65_536);
            let Ok(prev_pages) = memory.grow(&mut *caller, pages) else {
                return 0;
            };
            let Ok(grown_ptr) = u32::try_from(prev_pages.saturating_mul(65_536)) else {
                return 0;
            };
            grown_ptr
        }
    };
    if memory.write(&mut *caller, ptr as usize, &bytes).is_err() {
        return 0;
    }
    ((ptr as u64) << 32) | (bytes.len() as u64)
}

pub fn execute(invocation: Invocation) -> Result<ExtensionResponse, &'static str> {
    execute_inner(invocation, false)
}

/// Only the disposable worker enables its private, framed Core pipe.
pub fn execute_brokered(invocation: Invocation) -> Result<ExtensionResponse, &'static str> {
    execute_inner(invocation, true)
}

fn execute_inner(
    invocation: Invocation,
    brokered: bool,
) -> Result<ExtensionResponse, &'static str> {
    if invocation.input.api_version != 1
        || invocation.input.operation.is_empty()
        || invocation.input.operation.len() > 80
    {
        return Err("invalid_input");
    }
    if invocation.wasm.len() > MAX_MODULE * 4 / 3 + 4 {
        return Err("module_too_large");
    }
    let bytes = STANDARD
        .decode(invocation.wasm)
        .map_err(|_| "invalid_module")?;
    if bytes.len() > MAX_MODULE || !bytes.starts_with(b"\0asm") {
        return Err("invalid_module");
    }
    let mut config = Config::default();
    config.consume_fuel(true).allow_start_fn(false);
    config.enforced_limits(EnforcedLimits::strict());
    // Wasmi measures the value stack in bytes, independently of recursion depth.
    // 1 KiB rejected ordinary Rust/serde modules before their handler could run.
    config.set_max_stack_height(64 * 1024);
    config.set_max_recursion_depth(128);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, &bytes).map_err(|_| "invalid_module")?;

    // Explicit HTTP and versioned storage imports only; no WASI, SQL or filesystem.
    for import in module.imports() {
        if !(import.module() == "aether" && import.name() == "aether_host_http"
            || import.module() == "media"
                && matches!(
                    import.name(),
                    "media_host_storage_v1" | "media_host_objects_v1"
                ))
        {
            return Err("imports_forbidden");
        }
    }

    let limits = StoreLimitsBuilder::new()
        .memory_size(64 * 1024 * 1024)
        .memories(1)
        .tables(1)
        .table_elements(4096)
        .instances(1)
        .build();

    let host_state = HostState {
        limits,
        allowed_hosts: invocation.allowed_hosts,
        auth_headers: invocation.auth_headers,
        http_count: 0,
        max_http_requests: DEFAULT_MAX_HTTP_REQUESTS,
        max_response_size: DEFAULT_MAX_RESPONSE_SIZE,
        last_http_at: None,
        retry_after_seconds: None,
    };

    let mut store = Store::new(&engine, host_state);
    store.limiter(|state| &mut state.limits);
    // JSON byte arrays cross the broker before the guest parses provider data.
    // Multi-season TMDb/TVDB/fanart.tv details issue up to ten HTTP calls and
    // parse large JSON payloads inside the Wasmi interpreter.
    // Unoptimized debug builds interpret Wasmi ~10x slower, so keep a lower
    // ceiling there so infinite-loop tests still trap well before the 65 s timeout.
    const MAX_EXECUTION_FUEL: u64 = if cfg!(debug_assertions) {
        400_000_000
    } else {
        2_000_000_000
    };
    store
        .set_fuel(MAX_EXECUTION_FUEL)
        .map_err(|_| "runtime_error")?;

    let mut linker = Linker::new(&engine);
    let _ = linker.func_wrap(
        "aether",
        "aether_host_http",
        move |mut caller: Caller<'_, HostState>, ptr: u32, len: u32| -> u64 {
            if len as usize > MAX_JSON {
                let err_res: Result<HostHttpResponse, HostHttpError> = Err(HostHttpError {
                    code: "request_too_large".into(),
                    message: "Request size exceeds limit".into(),
                });
                return write_host_result_to_guest(&mut caller, err_res);
            }

            let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
                return 0;
            };

            let mut req_bytes = vec![0u8; len as usize];
            if memory.read(&caller, ptr as usize, &mut req_bytes).is_err() {
                return 0;
            }

            let parsed_req: Result<HostHttpRequest, _> = serde_json::from_slice(&req_bytes);
            let previous_retry = caller.data().retry_after_seconds;
            let result = match parsed_req {
                Ok(req) => execute_host_http(caller.data_mut(), req),
                Err(e) => Err(HostHttpError {
                    code: "invalid_json".into(),
                    message: e.to_string(),
                }),
            };

            if brokered
                && previous_retry.is_none()
                && let Some(seconds) = caller.data().retry_after_seconds
            {
                let _ = write_frame(
                    &mut std::io::stdout().lock(),
                    &serde_json::json!({"kind":"provider_retry","retryAfterSeconds":seconds}),
                );
            }

            let received = result.as_ref().map_or(0, |response| response.body.len()) as u64;
            if let Ok(left) = caller.get_fuel() {
                let _ = caller.set_fuel(left.saturating_add(received * FUEL_PER_RESPONSE_BYTE));
            }
            let packed = write_host_result_to_guest(&mut caller, result);
            if packed == 0 {
                let err_res: Result<HostHttpResponse, HostHttpError> = Err(HostHttpError {
                    code: "response_too_large".into(),
                    message: "Response exceeds guest allocation limit".into(),
                });
                return write_host_result_to_guest(&mut caller, err_res);
            }
            packed
        },
    );

    for (name, kind) in [
        ("media_host_storage_v1", "storage"),
        ("media_host_objects_v1", "objects"),
    ] {
        linker
            .func_wrap(
                "media",
                name,
                move |mut caller: Caller<'_, HostState>, ptr: u32, len: u32| -> u64 {
                    let fail = |code: &str| serde_json::json!({"Err":{"code":code,"message":code}});
                    if !brokered {
                        return write_host_result_to_guest(
                            &mut caller,
                            fail("storage_unavailable"),
                        );
                    }
                    if len as usize > MAX_JSON {
                        return write_host_result_to_guest(&mut caller, fail("request_too_large"));
                    }
                    let Some(Extern::Memory(memory)) = caller.get_export("memory") else {
                        return 0;
                    };
                    let mut bytes = vec![0; len as usize];
                    if memory.read(&caller, ptr as usize, &mut bytes).is_err() {
                        return 0;
                    }
                    let Ok(request) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                        return write_host_result_to_guest(&mut caller, fail("invalid_request"));
                    };
                    let result = (|| {
                        write_frame(
                            &mut std::io::stdout().lock(),
                            &serde_json::json!({"kind":kind,"request":request}),
                        )?;
                        read_frame::<serde_json::Value>(&mut std::io::stdin().lock(), MAX_JSON)
                    })()
                    .unwrap_or_else(|_| fail("broker_unavailable"));
                    write_host_result_to_guest(&mut caller, result)
                },
            )
            .map_err(|_| "runtime_error")?;
    }

    let instance = linker
        .instantiate_and_start(&mut store, &module)
        .map_err(|_| "instantiation_failed")?;
    let memory = instance
        .get_memory(&store, "memory")
        .ok_or("missing_memory")?;
    let alloc = instance
        .get_typed_func::<u32, u32>(&store, "media_alloc")
        .map_err(|_| "invalid_abi")?;
    let run = instance
        .get_typed_func::<(u32, u32), u64>(&store, "media_run")
        .map_err(|_| "invalid_abi")?;
    let input = serde_json::to_vec(&invocation.input).map_err(|_| "invalid_input")?;
    if input.len() > media_extension_sdk::MAX_INPUT_JSON {
        return Err("input_too_large");
    }
    let ptr = alloc
        .call(&mut store, input.len() as u32)
        .map_err(|error| trapped(&error, memory.data(&store).len()))?;
    // A guest built for ABI 1.0 refuses more than MAX_JSON by returning a null buffer.
    if ptr == 0 {
        return Err("input_too_large");
    }
    memory
        .write(&mut store, ptr as usize, &input)
        .map_err(|_| "invalid_pointer")?;
    let packed = run
        .call(&mut store, (ptr, input.len() as u32))
        .map_err(|error| trapped(&error, memory.data(&store).len()))?;
    let length = (packed & 0xffff_ffff) as usize;
    if length == 0 || length > MAX_JSON {
        return Err("invalid_output_size");
    }
    let mut output = vec![0; length];
    memory
        .read(&store, (packed >> 32) as usize, &mut output)
        .map_err(|_| "invalid_pointer")?;
    let response: ExtensionResponse =
        serde_json::from_slice(&output).map_err(|_| "invalid_output")?;
    if response.api_version != 1 {
        return Err("invalid_output");
    }
    Ok(response)
}

thread_local! {
    static LAST_TRAP: std::cell::Cell<Option<Trap>> = const { std::cell::Cell::new(None) };
}

/// Why the last guest call on this thread trapped. The public error stays
/// `execution_trapped`; this detail only reaches the server log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trap {
    /// `out_of_fuel` (CPU budget), `stack_overflow`, `guest_abort` (a panic, or an
    /// allocation refused at the memory cap), `memory_out_of_bounds`, `guest_fault`, `host_error`.
    pub reason: &'static str,
    /// Linear memory the guest held when it stopped; near the cap means it ran out.
    pub memory_bytes: usize,
}

pub fn last_trap() -> Option<Trap> {
    LAST_TRAP.with(std::cell::Cell::get)
}

fn trapped(error: &wasmi::Error, memory_bytes: usize) -> &'static str {
    use wasmi::TrapCode;
    let reason = match error.as_trap_code() {
        Some(TrapCode::OutOfFuel) => "out_of_fuel",
        Some(TrapCode::StackOverflow) => "stack_overflow",
        Some(TrapCode::UnreachableCodeReached) => "guest_abort",
        Some(TrapCode::MemoryOutOfBounds) => "memory_out_of_bounds",
        Some(_) => "guest_fault",
        None => "host_error",
    };
    LAST_TRAP.with(|last| {
        last.set(Some(Trap {
            reason,
            memory_bytes,
        }))
    });
    "execution_trapped"
}

/// Length prefix bounds allocation before JSON parsing. No guest data is logged.
pub fn read_frame<T: serde::de::DeserializeOwned>(
    reader: &mut impl std::io::Read,
    maximum: usize,
) -> Result<T, &'static str> {
    let mut header = [0; 4];
    reader.read_exact(&mut header).map_err(|_| "frame_io")?;
    let len = u32::from_be_bytes(header) as usize;
    if len > maximum {
        return Err("frame_too_large");
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).map_err(|_| "frame_io")?;
    serde_json::from_slice(&bytes).map_err(|_| "frame_json")
}
pub fn write_frame(
    writer: &mut impl std::io::Write,
    value: &impl Serialize,
) -> Result<(), &'static str> {
    let bytes = serde_json::to_vec(value).map_err(|_| "frame_json")?;
    let len = u32::try_from(bytes.len()).map_err(|_| "frame_too_large")?;
    writer
        .write_all(&len.to_be_bytes())
        .map_err(|_| "frame_io")?;
    writer.write_all(&bytes).map_err(|_| "frame_io")?;
    writer.flush().map_err(|_| "frame_io")
}

#[cfg(test)]
thread_local! {static TEST_HTTP_BODY: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };}

#[cfg(test)]
type TestHttpResponses = std::collections::VecDeque<(String, Vec<u8>)>;

#[cfg(test)]
thread_local! {static TEST_HTTP_SEQUENCE: std::cell::RefCell<Option<TestHttpResponses>> = const { std::cell::RefCell::new(None) };}

#[cfg(test)]
mod provider_budget_tests;

#[cfg(test)]
mod storage_frames {
    use super::*;
    #[test]
    fn metadata_guest_handles_normal_sized_search_response() {
        let package: media_extension_sdk::Package = serde_json::from_str(include_str!(
            "../../embedded_plugins/tmdb-0.1.1.package.json"
        ))
        .unwrap();
        let items: Vec<_>=(1..=20).map(|id|serde_json::json!({"id":id,"title":format!("Synthetic film {id}"),"overview":"Synthetic plot. ".repeat(80),"release_date":"2024-01-01","poster_path":"/synthetic.jpg"})).collect();
        TEST_HTTP_BODY.with(|v| {
            *v.borrow_mut() =
                Some(serde_json::to_vec(&serde_json::json!({"results":items})).unwrap())
        });
        let mut invocation = Invocation::new(
            package.wasm,
            ExtensionRequest {
                api_version: 1,
                operation: "metadata.search".into(),
                input: serde_json::json!({"title":"Synthetic","mediaType":"movie","config":{"api_key":"synthetic"}}),
            },
        );
        invocation.allowed_hosts = package.manifest.http_hosts;
        let response =
            execute(invocation).expect("ordinary metadata must fit the bounded execution budget");
        assert_eq!(response.result.as_array().unwrap().len(), 20);
    }

    #[test]
    fn provider_cooldown_handles_delta_http_dates_and_bounds() {
        let now = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        assert_eq!(provider_retry_after(Some("120"), now), 120);
        assert_eq!(provider_retry_after(Some("0"), now), 1);
        assert_eq!(provider_retry_after(Some("999999"), now), 86_400);
        assert_eq!(provider_retry_after(Some("bad"), now), 30);
        assert_eq!(provider_retry_after(None, now), 30);
        let future = httpdate::fmt_http_date(now + Duration::from_secs(120));
        assert_eq!(provider_retry_after(Some(&future), now), 121);
        let past = httpdate::fmt_http_date(now - Duration::from_secs(120));
        assert_eq!(provider_retry_after(Some(&past), now), 1);
    }

    #[test]
    fn execution_admission_reserves_interactive_capacity_and_releases_on_drop() {
        let pool = ExecutionAdmission::new(4);
        let first = pool.try_acquire("a", ExecutionClass::Background).unwrap();
        let _second = pool.try_acquire("b", ExecutionClass::Background).unwrap();
        let _third = pool.try_acquire("c", ExecutionClass::Background).unwrap();
        assert!(pool.try_acquire("d", ExecutionClass::Background).is_none());
        assert!(pool.try_acquire("a", ExecutionClass::Interactive).is_none());
        let interactive = pool.try_acquire("d", ExecutionClass::Interactive).unwrap();
        assert!(pool.try_acquire("e", ExecutionClass::Interactive).is_none());
        drop(first);
        let _replacement = pool.try_acquire("a", ExecutionClass::Background).unwrap();
        drop(interactive);
        assert!(pool.try_acquire("e", ExecutionClass::Background).is_none());
        assert!(pool.try_acquire("e", ExecutionClass::Interactive).is_some());
    }

    #[tokio::test]
    async fn cancelled_invocation_releases_admission() {
        let pool = std::sync::Arc::new(ExecutionAdmission::new(2));
        let entered = std::sync::Arc::new(tokio::sync::Notify::new());
        let task_pool = pool.clone();
        let task_entered = entered.clone();
        let task = tokio::spawn(async move {
            let _permit = task_pool
                .try_acquire("a", ExecutionClass::Background)
                .unwrap();
            task_entered.notify_one();
            std::future::pending::<()>().await;
        });
        entered.notified().await;
        assert!(pool.try_acquire("a", ExecutionClass::Interactive).is_none());
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(pool.try_acquire("a", ExecutionClass::Background).is_some());
    }

    #[test]
    fn simultaneous_admission_never_overcommits_workers() {
        let pool = ExecutionAdmission::new(4);
        let start = std::sync::Barrier::new(24);
        let finish = std::sync::Barrier::new(24);
        let admitted = std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..24)
                .map(|index| {
                    let pool = &pool;
                    let start = &start;
                    let finish = &finish;
                    scope.spawn(move || {
                        start.wait();
                        let permit = pool
                            .try_acquire(&format!("extension-{index}"), ExecutionClass::Background);
                        let admitted = permit.is_some();
                        finish.wait();
                        drop(permit);
                        admitted
                    })
                })
                .collect();
            tasks
                .into_iter()
                .map(|task| task.join().unwrap())
                .filter(|admitted| *admitted)
                .count()
        });
        assert_eq!(admitted, 3);
        assert!(
            pool.try_acquire("replacement", ExecutionClass::Background)
                .is_some()
        );
    }

    #[test]
    fn broker_rejects_oversized_and_truncated_frames_before_parsing() {
        let header = (MAX_JSON as u32 + 1).to_be_bytes();
        assert_eq!(
            read_frame::<serde_json::Value>(&mut &header[..], MAX_JSON),
            Err("frame_too_large")
        );
        assert_eq!(
            read_frame::<serde_json::Value>(&mut &[0, 0, 0, 3, b'{'][..], MAX_JSON),
            Err("frame_io")
        );
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &serde_json::json!({"kind":"storage"})).unwrap();
        assert_eq!(
            read_frame::<serde_json::Value>(&mut &bytes[..], MAX_JSON).unwrap()["kind"],
            "storage"
        );
    }

    #[test]
    fn host_http_refused_guest_alloc_never_writes_at_zero_and_returns_structured_error() {
        let req_json = r#"{"url":"https://api.themoviedb.org/3/tv/1","method":"GET","headers":{}}"#;
        let escaped_req: String = req_json
            .as_bytes()
            .iter()
            .map(|b| format!("\\{b:02x}"))
            .collect();
        // Sentinel bytes at address 0: must remain untouched if media_alloc refuses (> 4096).
        // When media_alloc refuses the oversized Ok(HostHttpResponse), the host falls back to
        // writing a small Err(HostHttpError) which media_alloc accepts at offset 16384.
        // media_run returns a JSON ExtensionResponse wrapping the sentinel byte and host error.
        let ok_json = r#"{"apiVersion":1,"result":{"sentinelOk":true}}"#;
        let bad_json = r#"{"apiVersion":1,"result":{"sentinelOk":false}}"#;
        let escape =
            |s: &str| -> String { s.as_bytes().iter().map(|b| format!("\\{b:02x}")).collect() };
        let wat = format!(
            r#"(module
                (import "aether" "aether_host_http" (func $http (param i32 i32) (result i64)))
                (memory (export "memory") 2 2)
                (data (i32.const 0) "\de\ad\be\ef")
                (data (i32.const 8192) "{escaped_req}")
                (data (i32.const 32768) "{ok_esc}")
                (data (i32.const 33024) "{bad_esc}")
                (func (export "media_alloc") (param $len i32) (result i32)
                    (if (i32.gt_u (local.get $len) (i32.const 4096))
                        (then (return (i32.const 0)))
                    )
                    (i32.const 16384)
                )
                (func (export "media_run") (param i32 i32) (result i64)
                    (local $packed i64)
                    (local $ptr i32)
                    (local $len i32)
                    (local.set $packed (call $http (i32.const 8192) (i32.const {req_len})))
                    (local.set $ptr (i32.wrap_i64 (i64.shr_u (local.get $packed) (i64.const 32))))
                    (local.set $len (i32.wrap_i64 (local.get $packed)))
                    ;; Verify address 0 sentinel was NOT overwritten AND host returned a non-null error buffer
                    (if (i32.and
                            (i32.eq (i32.load (i32.const 0)) (i32.const 0xefbeadde))
                            (i32.and (i32.eq (local.get $ptr) (i32.const 16384)) (i32.gt_u (local.get $len) (i32.const 10)))
                        )
                        (then
                            (return (i64.or (i64.shl (i64.const 32768) (i64.const 32)) (i64.const {ok_len})))
                        )
                    )
                    (i64.or (i64.shl (i64.const 33024) (i64.const 32)) (i64.const {bad_len}))
                )
            )"#,
            req_len = req_json.len(),
            ok_esc = escape(ok_json),
            bad_esc = escape(bad_json),
            ok_len = ok_json.len(),
            bad_len = bad_json.len(),
        );
        let wasm = wat::parse_str(&wat).unwrap();
        // Body of 2000 bytes expands to ~8000 bytes as a JSON byte array, exceeding the guest's 4096 cap.
        TEST_HTTP_BODY.with(|v| *v.borrow_mut() = Some(vec![b'x'; 2000]));
        let mut invocation = Invocation::new(
            STANDARD.encode(wasm),
            ExtensionRequest {
                api_version: 1,
                operation: "metadata.details".into(),
                input: serde_json::json!({}),
            },
        );
        invocation.allowed_hosts = vec!["api.themoviedb.org".into()];
        let response = execute(invocation).expect(
            "refused guest allocation must return structured HostHttpError without trapping",
        );
        assert_eq!(response.result["sentinelOk"], serde_json::json!(true));
    }

    #[test]
    fn host_http_grows_memory_safely_when_legacy_guest_alloc_caps_large_response() {
        let req_json = r#"{"url":"https://api.themoviedb.org/3/tv/1","method":"GET","headers":{}}"#;
        let escape =
            |s: &str| -> String { s.as_bytes().iter().map(|b| format!("\\{b:02x}")).collect() };
        let ok_json = r#"{"apiVersion":1,"result":{"grownOk":true}}"#;
        let bad_json = r#"{"apiVersion":1,"result":{"grownOk":false}}"#;
        let wat = format!(
            r#"(module
                (import "aether" "aether_host_http" (func $http (param i32 i32) (result i64)))
                (memory (export "memory") 2 16)
                (data (i32.const 0) "\de\ad\be\ef")
                (data (i32.const 8192) "{req_esc}")
                (data (i32.const 32768) "{ok_esc}")
                (data (i32.const 33024) "{bad_esc}")
                (func (export "media_alloc") (param $len i32) (result i32)
                    (if (i32.gt_u (local.get $len) (i32.const 4096))
                        (then (return (i32.const 0)))
                    )
                    (i32.const 16384)
                )
                (func (export "media_run") (param i32 i32) (result i64)
                    (local $packed i64)
                    (local $ptr i32)
                    (local $len i32)
                    (local.set $packed (call $http (i32.const 8192) (i32.const {req_len})))
                    (local.set $ptr (i32.wrap_i64 (i64.shr_u (local.get $packed) (i64.const 32))))
                    (local.set $len (i32.wrap_i64 (local.get $packed)))
                    ;; Verify address 0 sentinel was NOT overwritten AND host placed response at page 2 (131072)
                    (if (i32.and
                            (i32.eq (i32.load (i32.const 0)) (i32.const 0xefbeadde))
                            (i32.and (i32.eq (local.get $ptr) (i32.const 131072)) (i32.gt_u (local.get $len) (i32.const 4096)))
                        )
                        (then
                            (return (i64.or (i64.shl (i64.const 32768) (i64.const 32)) (i64.const {ok_len})))
                        )
                    )
                    (i64.or (i64.shl (i64.const 33024) (i64.const 32)) (i64.const {bad_len}))
                )
            )"#,
            req_esc = escape(req_json),
            req_len = req_json.len(),
            ok_esc = escape(ok_json),
            bad_esc = escape(bad_json),
            ok_len = ok_json.len(),
            bad_len = bad_json.len(),
        );
        let wasm = wat::parse_str(&wat).unwrap();
        TEST_HTTP_BODY.with(|v| *v.borrow_mut() = Some(vec![b'x'; 2000]));
        let mut invocation = Invocation::new(
            STANDARD.encode(wasm),
            ExtensionRequest {
                api_version: 1,
                operation: "metadata.details".into(),
                input: serde_json::json!({}),
            },
        );
        invocation.allowed_hosts = vec!["api.themoviedb.org".into()];
        let response =
            execute(invocation).expect("legacy guest alloc cap must grow linear memory safely");
        assert_eq!(response.result["grownOk"], serde_json::json!(true));
    }
}
