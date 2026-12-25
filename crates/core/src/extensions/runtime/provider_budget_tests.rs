//! Opt-in real external guest against deterministic responses in the production Wasmi budget.
//! No network, account, signed package installation, or sibling workspace dependency in CI.
use super::*;
use serde_json::{Value, json};

struct OfflineResponses;
impl Drop for OfflineResponses {
    fn drop(&mut self) {
        TEST_HTTP_SEQUENCE.with(|queue| *queue.borrow_mut() = None);
    }
}

fn invoke(wasm: &[u8], operation: &str, mut input: Value, responses: Vec<(&str, Value)>) -> Value {
    input["config"] = json!({"api_key":"synthetic-project-key","access_model":"licensed","fallback_language":"en"});
    let _guard = OfflineResponses;
    TEST_HTTP_SEQUENCE.with(|queue| {
        *queue.borrow_mut() = Some(
            responses
                .into_iter()
                .map(|(endpoint, data)| {
                    (
                        format!("https://api4.thetvdb.com/v4/{endpoint}"),
                        serde_json::to_vec(&json!({"status":"success","data":data})).unwrap(),
                    )
                })
                .collect(),
        );
    });
    let mut invocation = Invocation::new(
        STANDARD.encode(wasm),
        ExtensionRequest {
            api_version: 1,
            operation: operation.into(),
            input,
        },
    );
    invocation.allowed_hosts = vec!["api4.thetvdb.com".into(), "artworks.thetvdb.com".into()];
    let result = execute(invocation)
        .expect("TVDB guest must fit actual Core Wasmi limits")
        .result;
    TEST_HTTP_SEQUENCE.with(|queue| {
        assert!(
            queue.borrow().as_ref().unwrap().is_empty(),
            "guest did not consume the expected provider responses"
        )
    });
    assert!(
        result.get("error").is_none(),
        "guest returned an error: {result}"
    );
    result
}

#[test]
#[ignore = "requires MEDIA_TEST_TVDB_WASM pointing to the optimized external TVDB guest"]
fn tvdb_guest_search_details_and_images_fit_core_wasmi_budget() {
    let wasm =
        std::fs::read(std::env::var_os("MEDIA_TEST_TVDB_WASM").expect("set MEDIA_TEST_TVDB_WASM"))
            .unwrap();
    assert!(wasm.len() <= MAX_MODULE);
    let login = json!({"token":"synthetic-private-token"});
    // Twenty ordinary populated results, not an empty-provider success test.
    let items: Vec<_> = (1..=20).map(|id| json!({"tvdb_id":id.to_string(),"type":"movie","name":format!("Synthetic film {id}"),"overview":"Synthetic plot. ".repeat(80)})).collect();
    let search = invoke(
        &wasm,
        "metadata.search",
        json!({"title":"Synthetic","mediaType":"movie"}),
        vec![
            ("login", login.clone()),
            ("search?limit=20&query=Synthetic&type=movie", json!(items)),
        ],
    );
    assert_eq!(search.as_array().unwrap().len(), 20);
    let record = json!({"id":42,"name":"Synthetic movie","overview":"Synthetic plot. ".repeat(80),"year":"2024","remoteIds":[{"sourceName":"IMDB","id":"tt0042"}],"artworks":[{"type":9,"image":"https://artworks.thetvdb.com/poster.jpg","language":"eng"}]});
    let details = invoke(
        &wasm,
        "metadata.details",
        json!({"id":"42","mediaType":"movie"}),
        vec![
            ("login", login.clone()),
            ("movies/42/extended", record.clone()),
            (
                "movies/42/translations/eng",
                json!({"name":"Synthetic movie","overview":"English translation"}),
            ),
        ],
    );
    assert_eq!(details["providerId"], "42");
    assert_eq!(details["externalIds"]["imdb"], "tt0042");
    let images = invoke(
        &wasm,
        "metadata.images",
        json!({"id":"42","mediaType":"movie"}),
        vec![
            ("login", login),
            ("movies/42/extended", record),
            ("artwork/types", json!([{"id":9,"name":"Movie Poster"}])),
        ],
    );
    assert_eq!(images.as_array().unwrap().len(), 1);
    assert_eq!(images[0]["imageType"], "poster");
}

/// A long series: nine seasons of episodes whose guest stars make up most of the 4.5 MB received.
#[test]
#[ignore = "requires MEDIA_TEST_TMDB_WASM pointing to the optimized external TMDb guest"]
fn tmdb_guest_details_of_a_long_series_fit_core_wasmi_budget() {
    let wasm =
        std::fs::read(std::env::var_os("MEDIA_TEST_TMDB_WASM").expect("set MEDIA_TEST_TMDB_WASM"))
            .unwrap();
    let guest = json!({"character":"Synthetic character (voice)","credit_id":"0123456789abcdef01234567","order":1,"adult":false,"gender":2,"id":1,"known_for_department":"Acting","name":"Synthetic Person","original_name":"Synthetic Person","popularity":1.234,"profile_path":"/synthetic-profile-picture.jpg"});
    let episodes: Vec<_> = (1..=30)
        .map(|number| json!({"episode_number":number,"name":format!("Episode {number}"),"overview":"Synthetic plot. ".repeat(20),"still_path":format!("/still-{number}.jpg"),"guest_stars":vec![&guest; 60]}))
        .collect();
    let season = serde_json::to_vec(&json!({"name":"Season","episodes":episodes})).unwrap();
    let seasons: Vec<_> = (1..=22)
        .map(|number| json!({"season_number":number}))
        .collect();
    let url = |path: String| format!("https://api.themoviedb.org/3/{path}api_key=synthetic");
    let mut responses = vec![(
        url("tv/42?language=fr-FR&append_to_response=credits%2Cexternal_ids&".into()),
        serde_json::to_vec(&json!({"name":"Synthetic","seasons":seasons})).unwrap(),
    )];
    responses.extend((1..DEFAULT_MAX_HTTP_REQUESTS).map(|number| {
        let path = format!("tv/42/season/{number}?language=fr-FR&");
        (url(path), season.clone())
    }));
    let _guard = OfflineResponses;
    TEST_HTTP_SEQUENCE.with(|queue| *queue.borrow_mut() = Some(responses.into()));
    let mut invocation = Invocation::new(
        STANDARD.encode(wasm),
        ExtensionRequest {
            api_version: 1,
            operation: "metadata.details".into(),
            input: json!({"id":"42","mediaType":"tv_show","config":{"api_key":"synthetic"}}),
        },
    );
    invocation.allowed_hosts = vec!["api.themoviedb.org".into()];
    let details = execute(invocation)
        .expect("TMDb guest must fit actual Core Wasmi limits")
        .result;
    assert_eq!(
        details["seasons"][0]["episodes"][0]["stillUrl"],
        "https://image.tmdb.org/t/p/original/still-1.jpg"
    );
}
