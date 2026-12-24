use super::tests::{auth_fixture, jwt, mock_requests, pending_attempt, test_service};
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn service(url: &str) -> (GfnService, PathBuf) {
    let (mut service, path) = test_service(url);
    service.endpoints.service_urls = format!("{url}/providers");
    service.endpoints.server_info = Some(format!("{url}/v2/serverInfo"));
    service.endpoints.graphql = format!("{url}/graphql");
    service.endpoints.subscription = format!("{url}/subscription");
    let mut state = service.state.lock().unwrap();
    state.session = Some(auth_fixture("account-a"));
    state.generation = 7;
    state.restore_attempted = true;
    drop(state);
    (service, path)
}

fn directory(id: &str, host: &str) -> Value {
    json!({"gfnServiceInfo":{"gfnServiceEndpoints":[{
        "idpId":id,"loginProviderCode":"ALLIANCE","loginProviderDisplayName":"Alliance fixture",
        "streamingServiceUrl":format!("https://{host}/"),"loginProviderPriority":1
    }]}})
}

fn reconciliation_hint() -> Value {
    json!({"sessionId":"seat-a","ownerScope":{
        "userId":"account-a","providerIdpId":DEFAULT_IDP_ID,"generation":999
    },"streamingBaseUrl":"https://forged.nvidiagrid.net/"})
}

#[test]
fn restarted_cleanup_recovers_only_from_authenticated_exact_seat_evidence() {
    for scenario in [
        "delete",
        "absent",
        "target-absent",
        "wrong-account",
        "wrong-get-id",
    ] {
        let seat = json!({"sessionId":"seat-a","status":3,"sessionRequestData":{"appId":123}});
        let mut responses = vec![
            (200, json!({"metaData":[]})),
            (
                200,
                json!({"requestStatus":{"statusCode":1},"sessions":if scenario == "absent" {json!([])} else {json!([seat.clone()])}}),
            ),
        ];
        if matches!(scenario, "delete" | "wrong-get-id" | "target-absent") {
            responses.push((
                if scenario == "target-absent" {
                    404
                } else {
                    200
                },
                json!({"requestStatus":{"statusCode":1},"session":if scenario == "wrong-get-id" {
                    json!({"sessionId":"unrelated-seat","status":3})
                } else {seat}}),
            ));
        }
        if scenario == "delete" {
            responses.push((204, json!({})));
        }
        let (url, worker) = mock_requests(responses, |index, request| {
            assert!(!request.contains("attacker.example"));
            if index == 3 {
                assert!(request.starts_with("DELETE /v2/session/seat-a "));
            } else {
                assert!(request.starts_with("GET "));
            }
            assert!(request.contains("GFNJWT test-access"));
        });
        let (mut service, path) = service(&url);
        let marker = path.join("pending-session-cleanup.json");
        std::fs::write(&marker, serde_json::to_vec(&json!({
            "sessionId":"seat-a","streamingBaseUrl":"https://attacker.example/",
            "owner":[DEFAULT_IDP_ID, if scenario == "wrong-account" {"account-b"} else {"account-a"}],
            "cleanupPending":true
        })).unwrap()).unwrap();
        service.cloudmatch =
            CloudMatchService::with_cleanup_path(service.client.clone(), marker.clone());
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        service.remote_sessions(&json!({}), &json!({})).unwrap();
        if scenario != "absent" {
            let result = service.stop_session(&json!({"sessionId":"seat-a"}), &json!({}));
            if matches!(scenario, "delete" | "target-absent") {
                assert_eq!(result.unwrap()["stopped"], true);
            } else {
                assert_eq!(
                    result.unwrap_err().code,
                    if scenario == "wrong-account" {
                        "session_cleanup_pending"
                    } else {
                        "upstream_error"
                    }
                );
            }
        }
        let resolved = matches!(scenario, "delete" | "absent" | "target-absent");
        assert_eq!(!marker.exists(), resolved, "{scenario}");
        assert_eq!(
            service.cloudmatch.admit_create().is_ok(),
            resolved,
            "{scenario}"
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn failed_attach_provenance_keeps_exact_seat_retry_and_stop_available() {
    for reconcile in [false, true] {
        for retry in [false, true] {
            let ready = json!({"requestStatus":{"statusCode":1},"session":{
                "sessionId":"seat-a","status":3,"sessionRequestData":{"appId":123,
                    "secureRTSPSupported":false,"metaData":[{"key":"GSStreamerType","value":"WebRTC"}]},
                "connectionInfo":[{"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","port":443,"resourcePath":"/nvst/"}]
            }});
            let ack = (200, json!({"requestStatus":{"statusCode":1}}));
            let mut responses = Vec::new();
            if reconcile {
                responses.extend(vec![(200, json!({"metaData":[]})),
                (200, json!({"requestStatus":{"statusCode":1},"sessions":[ready["session"].clone()]}))]);
            }
            responses.push((200, ready.clone()));
            if !reconcile {
                responses.push(ack.clone());
            }
            if retry {
                responses.push((200, ready));
                responses.push(ack);
            } else {
                responses.push((204, json!({})));
            }
            let (url, worker) = mock_requests(responses, |_, request| {
                assert!(!request.contains("unrelated-seat"));
                assert!(request.contains("GFNJWT test-access"));
            });
            let (mut service, path) = service(&url);
            service
                .cloudmatch
                .set_test_control_base(url::Url::parse(&url).unwrap());
            std::fs::create_dir(path.join("webrtc-session.json")).unwrap();
            if !reconcile {
                service.cloudmatch.seed_discovered_sessions(&[
                    json!({"sessionId":"seat-a","streamingBaseUrl":DEFAULT_STREAMING_URL}),
                ]);
                service.session_routing.lock().unwrap().discovery_owner =
                    Some((DEFAULT_IDP_ID.into(), "account-a".into(), 7));
            }
            let settings = json!({"webrtcCompatibilityMode":"on"});
            let result = if reconcile {
                service.reconcile_active_session(&reconciliation_hint(), &settings)
            } else {
                service.claim_session(&json!({"sessionId":"seat-a"}), &settings)
            };
            assert_eq!(result.unwrap_err().code, "session_provenance_unavailable");
            assert!(service.cloudmatch.active()["session"].is_null());
            assert!(
                service
                    .session_routing
                    .lock()
                    .unwrap()
                    .active_owner
                    .is_none()
            );
            if retry {
                std::fs::remove_dir(path.join("webrtc-session.json")).unwrap();
                let result = service
                    .claim_session(&json!({"sessionId":"seat-a"}), &settings)
                    .unwrap();
                assert_eq!(result["session"]["sessionId"], "seat-a");
                assert!(
                    service
                        .session_routing
                        .lock()
                        .unwrap()
                        .active_owner
                        .is_some()
                );
            } else {
                assert_eq!(
                    service
                        .stop_session(&json!({"sessionId":"seat-a"}), &settings)
                        .unwrap()["stopped"],
                    true
                );
            }
            worker.join().unwrap();
            std::fs::remove_dir_all(path).unwrap();
        }
    }
}

#[test]
fn claimed_game_session_prepares_with_that_games_stream_overrides() {
    for (catalog_app_id, bitrate) in [(Some(" game "), 30), (Some(" "), 75), (None, 75)] {
        let ready = json!({"requestStatus":{"statusCode":1},"session":{
            "sessionId":"seat-a","status":3,"sessionRequestData":{"appId":123,
                "secureRTSPSupported":false,"metaData":[{"key":"GSStreamerType","value":"WebRTC"}]},
            "connectionInfo":[{"usage":14,"appLevelProtocol":4,"ip":"seat.partner.example","port":443,"resourcePath":"/nvst/"}]
        }});
        let (url, worker) = mock_requests(
            vec![
                (200, ready),
                (200, json!({"requestStatus":{"statusCode":1}})),
            ],
            |_, _| {},
        );
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        service.cloudmatch.seed_discovered_sessions(&[
            json!({"sessionId":"seat-a","streamingBaseUrl":DEFAULT_STREAMING_URL}),
        ]);
        service.session_routing.lock().unwrap().discovery_owner =
            Some((DEFAULT_IDP_ID.into(), "account-a".into(), 7));
        let settings = json!({"webrtcCompatibilityMode":"on", "maxBitrateMbps":75,
            "gameStreamOverrides":{"game":{"maxBitrateMbps":30}}});
        let mut params = json!({"sessionId":"seat-a"});
        if let Some(game) = catalog_app_id {
            params["catalogAppId"] = json!(game);
        }
        let claimed = service.claim_session(&params, &settings).unwrap();
        let expected_game = if bitrate == 30 {
            json!("game")
        } else {
            Value::Null
        };
        assert_eq!(claimed["session"]["catalogAppId"], expected_game);
        // The owned seat, not the caller's copy, names the game whose overrides apply.
        let prepared = service
            .prepare_owned_stream(
                &json!({"session":{"sessionId":"seat-a","catalogAppId":"forged"}}),
                |params| {
                    crate::settings::prepared_stream_settings(&settings, params)
                        .map_err(ServiceError::invalid)
                },
            )
            .unwrap();
        assert_eq!(prepared["maxBitrateMbps"], bitrate, "{catalog_app_id:?}");
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn cancelled_claim_fences_handover_and_retains_exact_seat_stop() {
    for cancel_on in [0, 1] {
        let requests = std::sync::Arc::new(crate::requests::Requests::default());
        let permit = requests.admit("claim", "session.claim").unwrap();
        let remote_requests = requests.clone();
        let mut responses = vec![(
            200,
            json!({"requestStatus":{"statusCode":1},"session":{
                "sessionId":"seat-a","status":3,"sessionRequestData":{"appId":123}
            }}),
        )];
        if cancel_on == 1 {
            responses.push((200, json!({"requestStatus":{"statusCode":1}})));
        }
        responses.push((204, json!({})));
        let (url, worker) = mock_requests(responses, move |index, request| {
            if index == 0 {
                assert!(request.starts_with("GET /v2/session/seat-a "));
            } else if cancel_on == 1 && index == 1 {
                assert!(request.starts_with("PUT /v2/session/seat-a?"));
                assert!(request.contains("RESUME"));
            } else {
                assert!(request.starts_with("DELETE /v2/session/seat-a "));
            }
            if index == cancel_on {
                remote_requests.cancel("claim");
            }
        });
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        service.cloudmatch.seed_discovered_sessions(&[
            json!({"sessionId":"seat-a","streamingBaseUrl":DEFAULT_STREAMING_URL}),
        ]);
        service.session_routing.lock().unwrap().discovery_owner =
            Some((DEFAULT_IDP_ID.into(), "account-a".into(), 7));
        let result = crate::requests::scope(permit.token.clone(), || {
            service.claim_session(&json!({"sessionId":"seat-a"}), &json!({}))
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert!(service.cloudmatch.active()["session"].is_null());
        assert!(
            service
                .session_routing
                .lock()
                .unwrap()
                .active_owner
                .is_none()
        );
        assert_eq!(
            service
                .stop_session(&json!({"sessionId":"seat-a"}), &json!({}))
                .unwrap()["stopped"],
            true
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn hinted_active_get_restores_control_without_resuming_media() {
    let payload = json!({"requestStatus":{"statusCode":1},"session":{
        "sessionId":"seat-a","status":3,"sessionRequestData":{"appId":"123"},
        "sessionControlInfo":{"ip":"owned.nvidiagrid.net","port":443},
        "connectionInfo":[{"usage":16,"ip":"owned.nvidiagrid.net","port":443}]
    }});
    let (url, worker) = mock_requests(
        vec![
            (200, json!({"metaData":[]})),
            (
                200,
                json!({"requestStatus":{"statusCode":1},"sessions":[payload["session"].clone()]}),
            ),
            (200, payload.clone()),
            (200, payload),
        ],
        |index, request| {
            let path = match index {
                0 => "/v2/serverInfo",
                1 => "/v2/session",
                _ => "/v2/session/seat-a",
            };
            assert!(request.starts_with(&format!("GET {path} ")), "{request}");
            assert!(request.contains("GFNJWT test-access"));
            assert!(!request.contains("forged.nvidiagrid.net"));
        },
    );
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    assert!(service.active_session().unwrap()["session"].is_null());
    let restored = service
        .reconcile_active_session(&reconciliation_hint(), &json!({}))
        .unwrap();
    assert_eq!(restored["session"]["sessionId"], "seat-a");
    assert_eq!(restored["session"]["status"], 3);
    assert_ne!(restored["session"]["resumePending"], true);
    assert_ne!(restored["session"]["phase"], "resuming");
    assert_eq!(restored["session"]["ownerScope"]["generation"], 7);
    assert_eq!(
        service
            .reconcile_active_session(&reconciliation_hint(), &json!({}))
            .unwrap(),
        restored
    );
    assert_eq!(
        service
            .poll_session(&json!({"sessionId":"seat-a"}))
            .unwrap()["session"]["sessionId"],
        "seat-a"
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

fn reconciliation_discovery() -> Vec<(u16, Value)> {
    vec![
        (200, json!({"metaData":[]})),
        (
            200,
            json!({"requestStatus":{"statusCode":1},"sessions":[{
                "sessionId":"seat-a","status":3,"sessionRequestData":{"appId":"123"}
            }]}),
        ),
    ]
}

#[test]
fn hinted_active_get_rediscovers_then_reads_only_the_exact_seat() {
    let mut responses = reconciliation_discovery();
    responses.insert(1, (503, json!({})));
    responses.push((
        200,
        json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"seat-a","status":3}}),
    ));
    let paths = [
        "/v2/serverInfo",
        "/v2/session",
        "/v2/session",
        "/v2/session/seat-a",
    ];
    let (url, worker) = mock_requests(responses, move |index, request| {
        assert!(request.starts_with(&format!("GET {} ", paths[index])));
        assert!(request.contains("GFNJWT test-access"));
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    let result = service
        .reconcile_active_session(&reconciliation_hint(), &json!({}))
        .unwrap();
    assert_eq!(result["session"]["sessionId"], "seat-a");
    assert_eq!(result["session"]["ownerScope"]["generation"], 7);
    assert_eq!(
        result["session"]["streamingBaseUrl"],
        DEFAULT_STREAMING_URL.trim_end_matches('/')
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn hinted_active_get_validates_identity_and_keeps_unhinted_lookup_local() {
    let (service, path) = service("http://127.0.0.1:1");
    assert_eq!(
        service
            .reconcile_active_session(&json!({}), &json!({}))
            .unwrap(),
        json!({"session":null})
    );
    for hint in [
        json!({"sessionId":"seat-a"}),
        json!({"ownerScope":reconciliation_hint()["ownerScope"]}),
        json!({"sessionId":null,"ownerScope":reconciliation_hint()["ownerScope"]}),
        json!({"sessionId":"seat-a","ownerScope":{"userId":"","providerIdpId":DEFAULT_IDP_ID}}),
    ] {
        assert_eq!(
            service
                .reconcile_active_session(&hint, &json!({}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }
    for id in [
        "",
        "../other",
        "seat/a",
        "seat?other",
        "seat#other",
        "seat%2fother",
        " ",
        &"x".repeat(257),
    ] {
        let mut hint = reconciliation_hint();
        hint["sessionId"] = json!(id);
        assert_eq!(
            service
                .reconcile_active_session(&hint, &json!({}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }
    for key in ["userId", "providerIdpId"] {
        let mut hint = reconciliation_hint();
        hint["ownerScope"][key] = json!("other");
        assert_eq!(
            service
                .reconcile_active_session(&hint, &json!({}))
                .unwrap_err()
                .code,
            "session_owner_mismatch"
        );
        hint["ownerScope"][key] = json!("x".repeat(1025));
        assert_eq!(
            service
                .reconcile_active_session(&hint, &json!({}))
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }
    service.state.lock().unwrap().session = None;
    assert_eq!(
        service
            .reconcile_active_session(&reconciliation_hint(), &json!({}))
            .unwrap_err()
            .code,
        "authentication_required"
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn hinted_active_get_rebinds_existing_owner_but_rejects_other_seats() {
    let (service, path) = service("http://127.0.0.1:1");
    let seat = json!({"sessionId":"seat-a","status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    service.state.lock().unwrap().generation = 8;
    let result = service
        .reconcile_active_session(&reconciliation_hint(), &json!({}))
        .unwrap();
    assert_eq!(result["session"]["ownerScope"]["generation"], 8);
    assert_eq!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .as_ref()
            .unwrap()
            .last_published_generation,
        8
    );
    let mut hint = reconciliation_hint();
    hint["sessionId"] = json!("seat-b");
    assert_eq!(
        service
            .reconcile_active_session(&hint, &json!({}))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    service.state.lock().unwrap().session = Some(auth_fixture("account-b"));
    hint = reconciliation_hint();
    hint["ownerScope"]["userId"] = json!("account-b");
    assert_eq!(
        service
            .reconcile_active_session(&hint, &json!({}))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    assert_eq!(service.cloudmatch.active()["session"], seat);
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn hinted_active_get_preserves_phases_and_requires_authoritative_end() {
    for status in [1, 2, 3, 4, 5, 6, 7, 404] {
        let mut responses = reconciliation_discovery();
        responses.push((
            if status == 404 { 404 } else { 200 },
            json!({
                "requestStatus":{"statusCode":1},"session":{"sessionId":"seat-a","status":status}
            }),
        ));
        let (url, worker) =
            mock_requests(responses, |_, request| assert!(request.starts_with("GET ")));
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        let result = service
            .reconcile_active_session(&reconciliation_hint(), &json!({}))
            .unwrap();
        assert_eq!(result["scope"]["generation"], 7);
        if status == 404 {
            assert!(result["session"].is_null());
            assert_eq!(
                result["termination"],
                json!({"source":"cloudmatch-http","httpStatus":404,"sessionId":"seat-a","resumable":false})
            );
        } else {
            let phase = match status {
                1 => "preparing",
                2 => "ready",
                3 => "streaming",
                4 | 5 => "paused",
                6 => "resuming",
                _ => "finished",
            };
            assert_eq!(result["session"]["status"], status);
            assert_eq!(result["session"]["phase"], phase);
            assert_eq!(
                result["session"]["streamingBaseUrl"],
                DEFAULT_STREAMING_URL.trim_end_matches('/')
            );
            assert_ne!(result["session"]["resumePending"], true);
            if status == 7 {
                assert_eq!(
                    result["session"]["termination"],
                    json!({"source":"cloudmatch-session-status","status":7,"sessionId":"seat-a","resumable":false})
                );
            }
        }
        assert_eq!(
            service.cloudmatch.active()["session"].is_null(),
            status >= 7
        );
        assert_eq!(
            service
                .session_routing
                .lock()
                .unwrap()
                .active_owner
                .is_none(),
            status >= 7
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn hinted_active_get_never_treats_discovery_or_read_errors_as_termination() {
    for scenario in [
        "missing",
        "other-seat",
        "forbidden",
        "discovery-forbidden",
        "network-error",
        "server-error",
        "wrong-get-seat",
        "invalid-status",
    ] {
        let mut responses = reconciliation_discovery();
        let expected = match scenario {
            "missing" | "other-seat" => {
                responses[1].1["sessions"] = if scenario == "missing" {
                    json!([])
                } else {
                    json!([{"sessionId":"seat-b","status":3}])
                };
                "session_discovery_failed"
            }
            "forbidden" => {
                responses.push((403, json!({})));
                "authentication_required"
            }
            "discovery-forbidden" => {
                responses = vec![(403, json!({}))];
                "authentication_required"
            }
            "network-error" => "network_error",
            "server-error" => {
                responses.extend(vec![(503, json!({})); 3]);
                "upstream_error"
            }
            _ => {
                responses.push((
                    200,
                    json!({"requestStatus":{"statusCode":1},"session":{
                        "sessionId":if scenario == "wrong-get-seat" {"seat-b"} else {"seat-a"},
                        "status":if scenario == "invalid-status" {0} else {3}
                    }}),
                ));
                "upstream_error"
            }
        };
        let (url, worker) =
            mock_requests(responses, |_, request| assert!(request.starts_with("GET ")));
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        let error = service
            .reconcile_active_session(&reconciliation_hint(), &json!({}))
            .unwrap_err();
        assert_eq!(error.code, expected, "{scenario}: {error:?}");
        assert!(service.cloudmatch.active()["session"].is_null());
        assert!(
            service
                .session_routing
                .lock()
                .unwrap()
                .active_owner
                .is_none()
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn hinted_active_get_fences_cancellation_and_account_changes_before_adoption() {
    for cancel in [false, true] {
        for status in [3, 7, 404] {
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let mut responses = reconciliation_discovery();
            responses.push((if status == 404 {404} else {200}, json!({
                "requestStatus":{"statusCode":1},"session":{"sessionId":"seat-a","status":status}
            })));
            if cancel && status == 3 {
                responses.push((204, json!({})));
            }
            let (url, worker) = mock_requests(responses, move |index, request| {
                assert!(request.starts_with(if index == 3 {
                    "DELETE /v2/session/seat-a "
                } else {
                    "GET "
                }));
                if index == 2 {
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
            });
            let (mut service, path) = service(&url);
            service
                .cloudmatch
                .set_test_control_base(url::Url::parse(&url).unwrap());
            let requests = std::sync::Arc::new(crate::requests::Requests::default());
            let permit = requests.admit("restore", "session.active.get").unwrap();
            std::thread::scope(|threads| {
                let restoring = threads.spawn(|| {
                    crate::requests::scope(permit.token.clone(), || {
                        service.reconcile_active_session(&reconciliation_hint(), &json!({}))
                    })
                });
                entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                if cancel {
                    requests.cancel("restore");
                } else {
                    service.clear_cache();
                }
                release_tx.send(()).unwrap();
                assert_eq!(
                    restoring.join().unwrap().unwrap_err().code,
                    if cancel { "cancelled" } else { "stale_account" }
                );
            });
            assert!(service.cloudmatch.active()["session"].is_null());
            assert!(
                service
                    .session_routing
                    .lock()
                    .unwrap()
                    .active_owner
                    .is_none()
            );
            if cancel && status == 3 {
                assert_eq!(
                    service
                        .stop_session(&reconciliation_hint(), &json!({}))
                        .unwrap()["stopped"],
                    true
                );
            } else if !cancel {
                assert_eq!(
                    service
                        .stop_session(&reconciliation_hint(), &json!({}))
                        .unwrap_err()
                        .code,
                    "session_owner_mismatch"
                );
            }
            worker.join().unwrap();
            std::fs::remove_dir_all(path).unwrap();
        }
    }
}

#[test]
fn provider_regions_only_include_named_authenticated_zones() {
    let payload = json!({"metaData":[
        {"key":"gfn-regions","value":"North, South"},
        {"key":"local-region","value":"North"},
        {"key":"North","value":"https://north.partner.example"},
        {"key":"South","value":"https://south.partner.example"},
        {"key":"unlisted","value":"https://unlisted.partner.example"},
        {"key":"unsafe","value":"http://unsafe.partner.example"}
    ]});
    assert_eq!(
        json!(provider_region_entries(&payload)),
        json!([
            {"name":"North","url":"https://north.partner.example/"},
            {"name":"South","url":"https://south.partner.example/"}
        ])
    );
}

fn expire_discovery(service: &GfnService) {
    let mut state = service.state.lock().unwrap();
    state.providers_expires = None;
    state.providers_retry = None;
}

fn launch_params(id: &str) -> Value {
    json!({"appId":id,"variantId":id,"catalogAppId":"launch-fixture",
        "scope":scoped_result(json!({}), &auth_fixture("account-a"), 7)["scope"]})
}

fn launch_metadata() -> Vec<(u16, Value)> {
    vec![
        (200, json!({"requestStatus":{"serverId":"fixture-vpc"}})),
        (
            200,
            json!({"data":{"apps":{"items":[{"id":"launch-fixture","title":"Launch fixture",
            "gfn":{"playabilityState":"PLAYABLE"},"variants":[{"id":"123","appStore":"STEAM",
                "gfn":{"status":"AVAILABLE","library":{"status":"MANUAL","selected":true,"playStatus":"PLAYABLE"}}}]}]}}}),
        ),
        (
            200,
            json!({"data":{"appStoreDefinitions":[{"store":"STEAM","label":"Steam","features":[],"accountLinkingMetadata":{"isRequired":false}}]}}),
        ),
        (200, json!({"data":{"genreDefinitions":[]}})),
        (200, json!({"data":{"subscriptionDefinitions":[]}})),
        (
            200,
            json!({"data":{"userAccount":{"storesData":[],"subscriptions":[]}}}),
        ),
    ]
}

#[test]
fn fresh_create_provenance_failure_keeps_public_owner_and_durable_cleanup() {
    for stop in [false, true] {
        let mut responses = launch_metadata();
        responses.extend([
            (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1,
                "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}})),
            (204, json!({})),
        ]);
        let (url, worker) = mock_requests(responses, |index, request| {
            if index == 6 {
                assert!(request.starts_with("POST /v2/session?"));
            }
            if index == 7 {
                assert!(request.starts_with("DELETE /v2/session/fresh-seat "));
            }
        });
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        std::fs::create_dir(path.join("webrtc-session.json")).unwrap();
        let result = service.create_session(
            &launch_params("123"),
            &json!({"webrtcCompatibilityMode":"on"}),
            |settings| Ok(settings.clone()),
        );
        assert_eq!(result.unwrap_err().code, "session_provenance_unavailable");
        assert_eq!(
            service.active_session().unwrap()["session"]["sessionId"],
            "fresh-seat"
        );
        assert!(
            service
                .session_routing
                .lock()
                .unwrap()
                .active_owner
                .as_ref()
                .unwrap()
                .matches(&auth_fixture("account-a"), "fresh-seat")
        );
        let recovery = path.join("unresolved-allocation.json");
        let restarted = CloudMatchService::with_cleanup_path(
            service.client.clone(),
            path.join("pending-session-cleanup.json"),
        );
        assert_eq!(
            restarted
                .admit_create()
                .err()
                .expect("restart must retain the allocation obligation")
                .code,
            "session_allocation_recovery_required"
        );
        let record: Value = serde_json::from_slice(&std::fs::read(&recovery).unwrap()).unwrap();
        assert_eq!(record["sessionId"], "fresh-seat");
        if stop {
            assert_eq!(
                service
                    .stop_session(&json!({"sessionId":"fresh-seat"}), &json!({}))
                    .unwrap()["stopped"],
                true
            );
        } else {
            service.finish_session_create("fresh-seat", false).unwrap();
        }
        assert!(service.active_session().unwrap()["session"].is_null());
        assert!(service.cloudmatch.admit_create().is_ok());
        assert!(!recovery.exists());
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn fresh_create_write_ahead_record_survives_handoff_and_acceptance_until_stop() {
    let mut responses = launch_metadata();
    responses.extend([
        (
            200,
            json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1,
            "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}}),
        ),
        (204, json!({})),
        (204, json!({})),
    ]);
    let (url, worker) = mock_requests(responses, |index, request| {
        if index == 7 {
            assert!(request.starts_with("DELETE /v2/session/other-seat "));
        }
        if index == 8 {
            assert!(request.starts_with("DELETE /v2/session/fresh-seat "));
        }
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    service
        .create_session(&launch_params("123"), &json!({}), |settings| {
            Ok(settings.clone())
        })
        .unwrap();
    for accepted in [false, true] {
        if accepted {
            service.finish_session_create("fresh-seat", true).unwrap();
        }
        let restarted = CloudMatchService::with_cleanup_path(
            service.client.clone(),
            path.join("pending-session-cleanup.json"),
        );
        assert_eq!(
            restarted
                .admit_create()
                .err()
                .expect("restart before or after acceptance must retain ownership")
                .code,
            "session_allocation_recovery_required"
        );
        assert_eq!(
            restarted
                .finish_create("fresh-seat", false)
                .unwrap_err()
                .code,
            "session_allocation_unresolved"
        );
    }
    assert_eq!(
        service
            .cloudmatch
            .stop(
                &json!({"sessionId":"fresh-seat"}),
                &json!({}),
                &auth_fixture("account-b"),
                &service.device_id
            )
            .unwrap_err()
            .code,
        "session_allocation_unresolved"
    );
    service.cloudmatch.seed_discovered_sessions(&[
        json!({"sessionId":"other-seat","streamingBaseUrl":DEFAULT_STREAMING_URL}),
    ]);
    service.session_routing.lock().unwrap().discovery_owner =
        Some((DEFAULT_IDP_ID.into(), "account-a".into(), 7));
    service
        .stop_session(&json!({"sessionId":"other-seat"}), &json!({}))
        .unwrap();
    assert!(path.join("unresolved-allocation.json").exists());
    assert_eq!(
        service.active_session().unwrap()["session"]["sessionId"],
        "fresh-seat"
    );
    assert_eq!(
        service
            .stop_session(&json!({"sessionId":"fresh-seat"}), &json!({}))
            .unwrap()["stopped"],
        true
    );
    assert!(!path.join("unresolved-allocation.json").exists());
    assert!(service.cloudmatch.admit_create().is_ok());
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn failed_fresh_seat_identification_keeps_original_write_ahead_and_exact_cleanup() {
    let mut responses = launch_metadata();
    responses.extend([
        (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1}})),
        (204, json!({})),
    ]);
    let (path_tx, path_rx) = std::sync::mpsc::channel::<PathBuf>();
    let (url, worker) = mock_requests(responses, move |index, request| {
        if index == 6 {
            assert!(request.starts_with("POST /v2/session?"));
            std::fs::create_dir(
                path_rx
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .join("unresolved-allocation.tmp"),
            )
            .unwrap();
        }
        if index == 7 {
            assert!(request.starts_with("DELETE /v2/session/fresh-seat "));
        }
    });
    let (mut service, path) = service(&url);
    path_tx.send(path.clone()).unwrap();
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    let result = service.create_session(&launch_params("123"), &json!({}), |settings| {
        Ok(settings.clone())
    });
    assert_eq!(result.unwrap_err().code, "session_allocation_unresolved");
    assert!(service.active_session().unwrap()["session"].is_null());
    let record: Value =
        serde_json::from_slice(&std::fs::read(path.join("unresolved-allocation.json")).unwrap())
            .unwrap();
    assert!(record["sessionId"].is_null());
    let restarted = CloudMatchService::with_cleanup_path(
        service.client.clone(),
        path.join("pending-session-cleanup.json"),
    );
    assert_eq!(
        restarted.admit_create().err().unwrap().code,
        "session_allocation_recovery_required"
    );
    service.finish_session_create("fresh-seat", false).unwrap();
    assert!(!path.join("unresolved-allocation.json").exists());
    assert!(service.cloudmatch.admit_create().is_ok());
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn unrelated_terminal_poll_preserves_the_durable_allocation_obligation() {
    let mut responses = launch_metadata();
    responses.extend([
        (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1,
            "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}})),
        (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"other-seat","status":7}})),
        (204, json!({})),
    ]);
    let (url, worker) = mock_requests(responses, |index, request| {
        if index == 7 {
            assert!(request.starts_with("GET /v2/session/fresh-seat "));
        }
        if index == 8 {
            assert!(request.starts_with("DELETE /v2/session/fresh-seat "));
        }
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    service
        .create_session(&launch_params("123"), &json!({}), |settings| {
            Ok(settings.clone())
        })
        .unwrap();
    service.finish_session_create("fresh-seat", true).unwrap();
    assert_eq!(
        service
            .poll_session(&json!({"sessionId":"fresh-seat"}))
            .unwrap_err()
            .code,
        "upstream_error"
    );
    assert_eq!(
        service.active_session().unwrap()["session"]["sessionId"],
        "fresh-seat"
    );
    assert!(path.join("unresolved-allocation.json").exists());
    let restarted = CloudMatchService::with_cleanup_path(
        service.client.clone(),
        path.join("pending-session-cleanup.json"),
    );
    assert_eq!(
        restarted.admit_create().err().unwrap().code,
        "session_allocation_recovery_required"
    );
    service
        .stop_session(&json!({"sessionId":"fresh-seat"}), &json!({}))
        .unwrap();
    assert!(!path.join("unresolved-allocation.json").exists());
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn accepted_fresh_seat_authoritative_termination_clears_durable_obligation() {
    for status in [7, 404] {
        let mut responses = launch_metadata();
        responses.extend([
            (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1,
                "sessionControlInfo":{"ip":"seat.nvidiagrid.net","port":443}}})),
            (if status == 404 {404} else {200}, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":7}})),
        ]);
        let (url, worker) = mock_requests(responses, |index, request| {
            if index == 7 {
                assert!(request.starts_with("GET /v2/session/fresh-seat "));
            }
        });
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        service
            .create_session(&launch_params("123"), &json!({}), |settings| {
                Ok(settings.clone())
            })
            .unwrap();
        service.finish_session_create("fresh-seat", true).unwrap();
        service
            .poll_session(&json!({"sessionId":"fresh-seat"}))
            .unwrap();
        assert!(service.active_session().unwrap()["session"].is_null());
        assert!(!path.join("unresolved-allocation.json").exists());
        assert!(service.cloudmatch.admit_create().is_ok());
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn create_uses_the_launched_variant_hdr_metadata_without_saving_settings() {
    let directory = tempfile::tempdir().unwrap();
    let mut store =
        crate::settings::SettingsStore::load(Some(directory.path().to_owned())).unwrap();
    store.set("enableHdr", json!(true)).unwrap();
    store.set("webrtcCompatibilityMode", json!("off")).unwrap();
    let saved = store.all();
    let capabilities = json!({"protocolVersion":8,"nativeHdrSupported":true,"videoBackends":[{
        "backend":"d3d11","available":true,"codecs":[{"codec":"h265","available":true,
            "hdrSupported":true,"colorQualities":["8bit_420","10bit_420"],
            "hdrColorQualities":["10bit_420"]}]
    }]});
    for (features, expected_mode, expected_downgrade) in [
        (
            json!([{"key":"RTX_ENABLED","value":"true"}]),
            0,
            json!("game-unsupported"),
        ),
        (
            json!([{"key":"SUPPORTED_HDR_VERSION","values":["HDR"]}]),
            1,
            Value::Null,
        ),
        (Value::Null, 1, Value::Null),
    ] {
        let mut responses = launch_metadata();
        responses[1].1["data"]["apps"]["items"][0]["variants"][0]["gfn"]["features"] = features;
        responses.push((
            200,
            json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"hdr-seat","status":1}}),
        ));
        let (url, worker) = mock_requests(responses, move |index, request| {
            if index == 6 {
                let body: Value =
                    serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
                assert_eq!(body["sessionRequestData"]["sdrHdrMode"], expected_mode);
                assert_eq!(
                    body["sessionRequestData"]["clientRequestMonitorSettings"][0]["sdrHdrMode"],
                    expected_mode
                );
            }
        });
        let (mut service, path) = service(&url);
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        let mut params = launch_params("123");
        params["runtimeCapabilities"] = capabilities.clone();
        let settings =
            crate::cloudmatch::allocation_settings(&store.all(), &auth_fixture("account-a"));
        let created = service
            .create_session(&params, &settings, |settings| {
                crate::streamer::StreamerService::embedded_session_settings(settings, &capabilities)
                    .map_err(|error| ServiceError {
                        code: error.code,
                        message: error.message,
                    })
            })
            .unwrap();
        assert_eq!(created["session"]["hdrDowngrade"], expected_downgrade);
        assert_eq!(created["session"]["catalogAppId"], "launch-fixture");
        assert_eq!(created["session"]["appId"], "123");
        assert_eq!(
            service.cloudmatch.active()["session"]["catalogAppId"],
            "launch-fixture"
        );
        assert_eq!(
            service.cloudmatch.active()["session"]["hdrDowngrade"],
            expected_downgrade
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
    assert_eq!(store.all(), saved);
    assert_eq!(
        crate::settings::SettingsStore::load(Some(directory.path().to_owned()))
            .unwrap()
            .all(),
        saved
    );
}

#[test]
fn native_session_end_releases_owned_seat_before_next_allocation() {
    let mut responses = launch_metadata();
    responses.push((
        200,
        json!({"requestStatus":{"statusCode":1},"session":{
            "sessionId":"replacement-seat","status":1
        }}),
    ));
    let (url, worker) = mock_requests(responses, |index, request| {
        if index == 6 {
            assert!(request.starts_with("POST /v2/session?"), "{request}");
        }
        assert!(!request.starts_with("DELETE "));
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    let seat = json!({"sessionId":"ended-seat","status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    let notification = json!({"sessionId":"ended-seat","ownerScope":{
        "userId":"account-a","providerIdpId":DEFAULT_IDP_ID,"generation":7
    }});
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .is_none()
    );
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        false
    );
    let created = service
        .create_session(&launch_params("123"), &json!({}), |settings| {
            Ok(settings.clone())
        })
        .unwrap();
    assert_eq!(created["session"]["sessionId"], "replacement-seat");
    assert_eq!(
        service
            .finish_session_create("replacement-seat", true)
            .unwrap(),
        SessionCreateOutcome::HandedOff
    );
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        false
    );
    assert_eq!(
        service.cloudmatch.active()["session"]["sessionId"],
        "replacement-seat"
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_session_end_clears_the_same_seat_after_control_generation_changes() {
    let (service, path) = service("http://127.0.0.1:1");
    let seat = json!({"sessionId":"seat-a","status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    let old_snapshot = service.active_session().unwrap()["session"].clone();
    service.state.lock().unwrap().generation = 8;
    let restored = service
        .reconcile_active_session(&reconciliation_hint(), &json!({}))
        .unwrap();
    assert_eq!(restored["session"]["ownerScope"]["generation"], 8);
    assert_eq!(old_snapshot["ownerScope"]["generation"], 7);
    let notification =
        json!({"sessionId":old_snapshot["sessionId"],"ownerScope":old_snapshot["ownerScope"]});
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .is_none()
    );
    std::fs::remove_dir_all(path).unwrap();
}

fn created_native_session() -> (GfnService, PathBuf, Value) {
    let mut responses = launch_metadata();
    responses.push((
        200,
        json!({"requestStatus":{"statusCode":1},"session":{
            "sessionId":"ended-seat","status":3
        }}),
    ));
    let (url, worker) = mock_requests(responses, |index, request| {
        if index == 6 {
            assert!(request.starts_with("POST /v2/session?"));
        }
        assert!(!request.starts_with("DELETE "));
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    let created = service
        .create_session(&launch_params("123"), &json!({}), |settings| {
            Ok(settings.clone())
        })
        .unwrap();
    worker.join().unwrap();
    let notification = json!({"sessionId":created["session"]["sessionId"],
        "ownerScope":created["session"]["ownerScope"]});
    (service, path, notification)
}

#[test]
fn native_session_end_releases_created_obligation_across_restart() {
    let (service, path, notification) = created_native_session();
    assert_eq!(
        service.finish_session_create("ended-seat", true).unwrap(),
        SessionCreateOutcome::HandedOff
    );
    assert!(path.join("unresolved-allocation.json").is_file());
    let retained = CloudMatchService::with_cleanup_path(
        service.client.clone(),
        path.join("pending-session-cleanup.json"),
    );
    assert_eq!(
        retained.admit_create().err().unwrap().code,
        "session_allocation_recovery_required"
    );
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .is_none()
    );
    assert!(service.cloudmatch.admit_create().is_ok());
    assert!(!path.join("unresolved-allocation.json").exists());
    let restarted = CloudMatchService::with_cleanup_path(
        service.client.clone(),
        path.join("pending-session-cleanup.json"),
    );
    assert!(restarted.admit_create().is_ok());
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        false
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_session_end_preserves_created_obligation_for_foreign_notifications() {
    let (service, path, notification) = created_native_session();
    service.finish_session_create("ended-seat", true).unwrap();
    let record = std::fs::read(path.join("unresolved-allocation.json")).unwrap();
    for key in ["sessionId", "userId", "providerIdpId"] {
        let mut stale = notification.clone();
        if key == "sessionId" {
            stale[key] = json!("other-seat");
        } else {
            stale["ownerScope"][key] = json!("other-owner");
        }
        assert_eq!(
            service.acknowledge_session_end(&stale).unwrap()["cleared"],
            false
        );
        assert_eq!(
            service.cloudmatch.active()["session"]["sessionId"],
            "ended-seat"
        );
        assert!(
            service
                .session_routing
                .lock()
                .unwrap()
                .active_owner
                .is_some()
        );
        assert_eq!(
            std::fs::read(path.join("unresolved-allocation.json")).unwrap(),
            record
        );
        assert!(service.cloudmatch.admit_create().is_err());
    }
    service.acknowledge_session_end(&notification).unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_session_end_preserves_created_obligation_during_handoff() {
    let (service, path, notification) = created_native_session();
    assert_eq!(
        service
            .acknowledge_session_end(&notification)
            .unwrap_err()
            .code,
        "session_update_busy"
    );
    assert_eq!(
        service.cloudmatch.active()["session"]["sessionId"],
        "ended-seat"
    );
    assert!(path.join("unresolved-allocation.json").is_file());
    assert!(service.cloudmatch.admit_create().is_err());
    assert_eq!(
        service.finish_session_create("ended-seat", true).unwrap(),
        SessionCreateOutcome::HandedOff
    );
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_session_end_preserves_owner_until_durable_cleanup_succeeds() {
    let (service, path, notification) = created_native_session();
    service.finish_session_create("ended-seat", true).unwrap();
    let recovery = path.join("unresolved-allocation.json");
    let retained = path.join("unresolved-allocation.saved");
    std::fs::rename(&recovery, &retained).unwrap();
    std::fs::create_dir(&recovery).unwrap();
    assert_eq!(
        service
            .acknowledge_session_end(&notification)
            .unwrap_err()
            .code,
        "session_allocation_unresolved"
    );
    assert!(recovery.is_dir());
    assert_eq!(
        service.cloudmatch.active()["session"]["sessionId"],
        "ended-seat"
    );
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .as_ref()
            .unwrap()
            .matches(&auth_fixture("account-a"), "ended-seat")
    );
    assert!(service.cloudmatch.admit_create().is_err());
    std::fs::remove_dir(&recovery).unwrap();
    std::fs::rename(&retained, &recovery).unwrap();
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .is_none()
    );
    assert!(!recovery.exists());
    assert!(service.cloudmatch.admit_create().is_ok());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn native_session_end_rejects_stale_owners_and_preserves_pending_handoffs() {
    let (service, path) = service("http://127.0.0.1:1");
    let mut owner = auth_fixture("account-a");
    owner.tokens.expires_at = 0;
    owner.tokens.id_token_expires_at = Some(0);
    let seat = json!({"sessionId":"ended-seat","status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(owner, 7, &seat, None).unwrap());
    let notification = json!({"sessionId":"ended-seat","ownerScope":{
        "userId":"account-a","providerIdpId":DEFAULT_IDP_ID,"generation":7
    }});
    for (key, value) in [
        ("userId", json!("other")),
        ("providerIdpId", json!("other")),
    ] {
        let mut stale = notification.clone();
        stale["ownerScope"][key] = value;
        assert_eq!(
            service.acknowledge_session_end(&stale).unwrap()["cleared"],
            false
        );
        assert_eq!(
            service.cloudmatch.active()["session"]["sessionId"],
            "ended-seat"
        );
    }
    for invalid in [
        json!({}),
        json!({"sessionId":"ended-seat"}),
        json!({"sessionId":"","ownerScope":notification["ownerScope"]}),
        json!({"sessionId":"ended-seat","ownerScope":{"userId":"account-a","providerIdpId":""}}),
    ] {
        assert_eq!(
            service.acknowledge_session_end(&invalid).unwrap_err().code,
            "invalid_params"
        );
    }
    service
        .session_routing
        .lock()
        .unwrap()
        .active_owner
        .as_mut()
        .unwrap()
        .allocation_generation = Some(7);
    assert_eq!(
        service
            .acknowledge_session_end(&notification)
            .unwrap_err()
            .code,
        "session_update_busy"
    );
    assert_eq!(
        service.cloudmatch.active()["session"]["sessionId"],
        "ended-seat"
    );
    service
        .session_routing
        .lock()
        .unwrap()
        .active_owner
        .as_mut()
        .unwrap()
        .allocation_generation = None;
    service.state.lock().unwrap().session = None;
    assert_eq!(
        service.acknowledge_session_end(&notification).unwrap()["cleared"],
        true
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn owned_ad_reports_preserve_event_fields_without_accepting_foreign_session_routing() {
    let response = json!({"requestStatus":{"statusCode":1},"session":{
        "sessionId":"seat-a","status":2,"sessionAdsRequired":true,"sessionAds":[{"adId":"ad-b"}]}});
    let (url, worker) = mock_requests(vec![(200, response); 2], |index, request| {
        assert!(request.starts_with("PUT /v2/session/seat-a "));
        assert!(request.contains("GFNJWT test-access"));
        assert!(!request.contains("forged.nvidiagrid.net"));
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        let update = &body["adUpdates"][0];
        assert_eq!(update["adId"], "ad-a");
        assert_eq!(update["clientTimestamp"], 123456);
        assert_eq!(update["adAction"], if index == 0 { 4 } else { 5 });
        assert_eq!(
            update["watchedTimeInMs"],
            if index == 0 { 30000 } else { 0 }
        );
        assert_eq!(update["pausedTimeInMs"], 250);
        assert_eq!(
            update["cancelReason"],
            if index == 0 {
                Value::Null
            } else {
                json!("error")
            }
        );
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    let seat =
        json!({"sessionId":"seat-a","status":3,"streamingBaseUrl":"https://owned.nvidiagrid.net/"});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    for action in ["finish", "cancel"] {
        let result = service.report_session_ad(&json!({
            "sessionId":"seat-a","streamingBaseUrl":"https://forged.nvidiagrid.net/",
            "action":action,"adId":"ad-a","clientTimestamp":123456,
            "adReportIdentity":{"sessionId":"forged-seat","adId":"forged-ad"},
            "watchedTimeInMs":if action == "finish" {30000} else {-10},
            "pausedTimeInMs":250,"cancelReason":if action == "cancel" {json!("error")} else {Value::Null}
        })).unwrap();
        assert_eq!(
            result["adReportIdentity"],
            json!({"sessionId":"seat-a","adId":"ad-a"})
        );
        assert_eq!(
            result["session"]["adState"]["sessionAds"][0]["adId"],
            "ad-b"
        );
        let (output, messages) = std::sync::mpsc::channel();
        crate::publish_response(
            &output,
            "ad-report",
            &Ok((result.clone(), Some(("session.changed", result.clone())))),
        );
        let response = messages.try_recv().unwrap();
        let event = messages.try_recv().unwrap();
        assert_eq!(response["type"], "response");
        assert_eq!(event["name"], "session.changed");
        assert_eq!(response["result"], result);
        assert_eq!(event["payload"], result);
        assert!(messages.try_recv().is_err());
    }
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn ad_report_identity_rejects_unbounded_or_untyped_ids_before_remote_work() {
    let (service, path) = service("http://127.0.0.1:9");
    let seat = json!({"sessionId":"seat-a","status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    for ad_id in [
        Value::Null,
        json!(1),
        json!(""),
        json!("a".repeat(257)),
        json!("ad\nforged"),
    ] {
        assert_eq!(
            service
                .report_session_ad(&json!({
                    "sessionId":"seat-a","adId":ad_id,"action":"start"
                }))
                .unwrap_err()
                .code,
            "invalid_params"
        );
    }
    let seat = json!({"sessionId":"a".repeat(257),"status":3});
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(auth_fixture("account-a"), 7, &seat, None).unwrap());
    assert_eq!(
        service
            .report_session_ad(&json!({"adId":"ad-a","action":"start"}))
            .unwrap_err()
            .code,
        "invalid_params"
    );
    std::fs::remove_dir_all(path).unwrap();
}

fn reject_concurrent_create_during(discovery: bool) {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mut responses = if discovery { vec![] } else { launch_metadata() };
    responses.push((503, json!({})));
    let (url, worker) = mock_requests(responses, move |index, request| {
        if !discovery && index < 6 {
            return;
        }
        if discovery {
            assert!(request.starts_with("GET /providers "));
        } else {
            assert!(request.starts_with("POST /v2/session?"));
            let body: Value =
                serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(body["sessionRequestData"]["accountLinked"], true);
        }
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let (mut service, path) = service(&url);
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    if discovery {
        expire_discovery(&service);
    }
    let requests = std::sync::Arc::new(crate::requests::Requests::default());
    let permit = requests.admit("first-create", "session.create").unwrap();
    std::thread::scope(|threads| {
        let first = threads.spawn(|| {
            crate::requests::scope(permit.token.clone(), || {
                service.create_session(&launch_params("123"), &json!({}), |settings| {
                    Ok(settings.clone())
                })
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let service = &service;
        let second = threads.spawn(move || {
            result_tx
                .send(
                    service.create_session(&launch_params("456"), &json!({}), |settings| {
                        Ok(settings.clone())
                    }),
                )
                .unwrap()
        });
        let rejected = result_rx.recv_timeout(Duration::from_secs(1));
        if discovery {
            requests.cancel("first-create");
        }
        release_tx.send(()).unwrap();
        assert_eq!(
            first.join().unwrap().unwrap_err().code,
            if discovery {
                "cancelled"
            } else {
                "session_allocation_unresolved"
            }
        );
        assert_eq!(
            rejected
                .expect("concurrent RPC queued behind the first create")
                .unwrap_err()
                .code,
            "session_update_busy"
        );
        second.join().unwrap();
    });
    assert!(service.cloudmatch.active()["session"].is_null());
    if discovery {
        assert!(service.cloudmatch.admit_create().is_ok());
    } else {
        assert_eq!(
            service.cloudmatch.admit_create().err().unwrap().code,
            "session_allocation_recovery_required"
        );
    }
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn concurrent_rpc_create_is_rejected_before_cancelled_provider_preflight_finishes() {
    reject_concurrent_create_during(true);
}

#[test]
fn concurrent_rpc_create_is_rejected_before_failed_allocation_post_finishes() {
    reject_concurrent_create_during(false);
}

#[test]
fn stopping_same_owner_renews_expired_service_id_before_exactly_one_delete() {
    for status in [204, 401, 503] {
        let renewed_id = jwt("account-a", now_ms() + 3_600_000);
        let expected_id = renewed_id.clone();
        let delete_count = std::sync::Arc::new(AtomicUsize::new(0));
        let observed = delete_count.clone();
        let (url, worker) = mock_requests(
            vec![
                (
                    200,
                    json!({"access_token":"renewed-access","id_token":renewed_id,"expires_in":3600}),
                ),
                (status, json!({})),
            ],
            move |index, request| {
                if index == 0 {
                    assert!(request.starts_with("POST / "));
                    assert!(request.contains("client_id=test-client-id"));
                } else {
                    assert!(request.starts_with("DELETE /v2/session/owned-seat HTTP/1.1"));
                    assert!(request.contains(&format!("GFNJWT {expected_id}")));
                    assert!(!request.contains("expired-service-id"));
                    observed.fetch_add(1, Ordering::SeqCst);
                }
            },
        );
        let (mut service, path) = service(&url);
        let mut owner = auth_fixture("account-a");
        owner.tokens.id_token = Some("expired-service-id".into());
        owner.tokens.id_token_expires_at = Some(now_ms() - 1);
        service.state.lock().unwrap().session = Some(owner.clone());
        service.session_routing.lock().unwrap().active_owner = Some(
            ActiveSeatOwner::capture(owner, 7, &json!({"sessionId":"owned-seat"}), None).unwrap(),
        );
        service
            .cloudmatch
            .set_test_control_base(url::Url::parse(&url).unwrap());
        service
            .cloudmatch
            .seed_owned_session(json!({"sessionId":"owned-seat","status":3}));
        let result = service.stop_session(
            &json!({"sessionId":"owned-seat","streamingBaseUrl":"https://foreign.nvidiagrid.net/"}),
            &json!({}),
        );
        if status == 204 {
            assert_eq!(result.unwrap()["scope"]["userId"], "account-a");
            assert!(
                service
                    .session_routing
                    .lock()
                    .unwrap()
                    .active_owner
                    .is_none()
            );
        } else {
            assert_eq!(
                result.unwrap_err().code,
                if status == 401 {
                    "http_unauthorized"
                } else {
                    "upstream_error"
                }
            );
            assert_eq!(
                service.cloudmatch.active()["session"]["sessionId"],
                "owned-seat"
            );
        }
        worker.join().unwrap();
        assert_eq!(delete_count.load(Ordering::SeqCst), 1);
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn stopping_expired_foreign_owner_never_renews_or_deletes_with_selected_credentials() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (mut service, path) = service(&url);
    let mut owner = auth_fixture("account-a");
    owner.tokens.id_token = Some("expired-service-id".into());
    owner.tokens.id_token_expires_at = Some(now_ms() - 1);
    let mut selected = auth_fixture("account-b");
    selected.tokens.access_token = "foreign-access".into();
    service.state.lock().unwrap().session = Some(selected);
    service.state.lock().unwrap().generation = 8;
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(owner, 7, &json!({"sessionId":"owned-seat"}), None).unwrap());
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    service
        .cloudmatch
        .seed_owned_session(json!({"sessionId":"owned-seat","status":3}));
    assert_eq!(
        service
            .stop_session(&json!({"sessionId":"owned-seat"}), &json!({}))
            .unwrap_err()
            .code,
        "authentication_required"
    );
    assert_eq!(
        service
            .stop_session(&json!({"sessionId":"foreign-seat"}), &json!({}))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(
        service.cloudmatch.active()["session"]["sessionId"],
        "owned-seat"
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn discovery_transport_schema_and_untrusted_endpoints_remain_retryable_failures() {
    for payload in [
        json!("invalid discovery"),
        json!({"gfnServiceInfo":{"gfnServiceEndpoints":[]}}),
        directory("local", "localhost"),
    ] {
        let (url, worker) = mock_requests(vec![(200, payload)], |_, _| {});
        let (service, path) = service(&url);
        expire_discovery(&service);
        let result = service.providers().unwrap();
        assert_eq!(result["discovery"]["state"], "degraded");
        assert!(service.state.lock().unwrap().providers_expires.is_none());
        assert!(service.state.lock().unwrap().providers_retry.is_some());
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
    let (url, worker) = mock_requests(
        vec![(200, directory("outside", "outside.invalid"))],
        |_, _| {},
    );
    let (external_service, path) = service(&url);
    expire_discovery(&external_service);
    assert_eq!(
        external_service.providers().unwrap()["discovery"]["state"],
        "ready"
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
    let (service, path) = service("http://127.0.0.1:1");
    expire_discovery(&service);
    assert_eq!(
        service.providers().unwrap()["discovery"]["state"],
        "degraded"
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn discovery_honors_bounded_retry_after_and_rejects_malformed_json() {
    use std::io::{BufRead, BufReader, Write};
    for (status, body, retry) in [
        (429, "{}", "120".to_owned()),
        (
            429,
            "{}",
            httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(125)),
        ),
        (200, "{", String::new()),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let worker = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
            }
            write!(stream,"HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nRetry-After: {retry}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        });
        let (service, path) = service(&url);
        expire_discovery(&service);
        let result = service.providers().unwrap();
        assert_eq!(result["discovery"]["state"], "degraded");
        let delay = result["discovery"]["retryAfterMs"].as_u64().unwrap();
        assert!(delay <= 3_600_000);
        if status == 429 {
            assert!(delay > 115_000);
        } else {
            assert!(delay <= 30_000);
        }
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn library_and_vpc_use_the_same_explicit_proxy_without_direct_fallback() {
    let (proxy, worker) = mock_requests(
        vec![
            (200, json!({"requestStatus":{"serverId":"proxy-vpc"}})),
            (
                200,
                json!({"data":{"apps":{"items":[],"pageInfo":{"hasNextPage":false}}}}),
            ),
        ],
        |index, request| {
            if index == 0 {
                assert!(request.starts_with("GET http://metadata.fixture.invalid/v2/serverInfo "));
            } else {
                assert!(request.starts_with("POST http://catalog.fixture.invalid/graphql "));
                assert!(request.contains("proxy-vpc"));
            }
            assert!(request.contains("GFNJWT test-access"));
        },
    );
    let (mut service, path) = service("http://127.0.0.1:1");
    service.endpoints.server_info = Some("http://metadata.fixture.invalid/v2/serverInfo".into());
    service.endpoints.graphql = "http://catalog.fixture.invalid/graphql".into();
    let result = service
        .library_catalog(
            &json!({}),
            &json!({"sessionProxyEnabled":true,"sessionProxyUrl":proxy}),
        )
        .unwrap();
    assert_eq!(result["source"], "account-library");
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn advertised_default_provider_does_not_replace_an_explicit_selection() {
    let mut payload = directory("alliance", "alliance.nvidiagrid.net");
    payload["gfnServiceInfo"]["defaultProvider"] = json!("ALLIANCE");
    let (url, worker) = mock_requests(vec![(200, payload)], |_, _| {});
    let (service, path) = service(&url);
    expire_discovery(&service);
    let result = service.providers().unwrap();
    assert_eq!(result["defaultProviderIdpId"], "alliance");
    assert_eq!(
        service
            .start_device_login(&json!({"providerIdpId":"deleted"}))
            .unwrap_err()
            .code,
        "provider_unavailable"
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn failed_discovery_is_degraded_and_retries_without_remapping_explicit_identity() {
    let (url, worker) = mock_requests(
        vec![
            (503, json!({})),
            (200, directory("alliance", "alliance.nvidiagrid.net")),
        ],
        |_, request| {
            assert!(request.starts_with("GET /providers "));
            assert!(!request.to_ascii_lowercase().contains("authorization:"));
        },
    );
    let (service, path) = service(&url);
    expire_discovery(&service);
    service.state.lock().unwrap().providers.clear();
    let first = service.providers().unwrap();
    assert_eq!(first["discovery"]["state"], "degraded");
    assert!(service.state.lock().unwrap().providers.is_empty());
    assert!(first["discovery"]["retryAfterMs"].as_u64().unwrap() > 0);
    assert_eq!(
        service.providers().unwrap()["discovery"]["state"],
        "degraded"
    );
    assert_eq!(
        service
            .start_device_login(&json!({"providerIdpId":"missing-alliance"}))
            .unwrap_err()
            .code,
        "provider_unavailable"
    );
    expire_discovery(&service);
    let recovered = service.providers().unwrap();
    assert_eq!(recovered["discovery"]["state"], "ready");
    assert_eq!(recovered["providers"][0]["idpId"], "alliance");
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn discovery_reconciles_only_matching_provider_and_fences_changed_or_removed_routes() {
    let (url, worker) = mock_requests(
        vec![
            (503, json!({})),
            (200, directory("alliance", "new.nvidiagrid.net")),
            (200, directory("another", "other.nvidiagrid.net")),
        ],
        |_, _| {},
    );
    let (service, path) = service(&url);
    {
        let mut state = service.state.lock().unwrap();
        let session = state.session.as_mut().unwrap();
        session.provider.idp_id = "alliance".into();
        session.provider.streaming_service_url = "https://old.nvidiagrid.net/".into();
        state.providers.clear();
    }
    expire_discovery(&service);
    assert_eq!(
        service.providers().unwrap()["providers"][0]["idpId"],
        "alliance"
    );
    let (old, generation) = service
        .authenticated_snapshot(TokenPurpose::ServiceId, false)
        .unwrap();
    assert_eq!(
        old.provider.streaming_service_url,
        "https://old.nvidiagrid.net/"
    );
    expire_discovery(&service);
    service.providers().unwrap();
    assert_eq!(
        service.check_scope(&old, generation).unwrap_err().code,
        "stale_account"
    );
    let (new, generation) = service
        .authenticated_snapshot(TokenPurpose::ServiceId, false)
        .unwrap();
    assert_eq!(
        new.provider.streaming_service_url,
        "https://new.nvidiagrid.net/"
    );
    expire_discovery(&service);
    service.providers().unwrap();
    assert_eq!(
        service.check_scope(&new, generation).unwrap_err().code,
        "stale_account"
    );
    assert_eq!(
        service
            .authenticated_snapshot(TokenPurpose::ServiceId, false)
            .unwrap_err()
            .code,
        "provider_unavailable"
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn server_info_failures_never_dispatch_a_generic_library_query() {
    for (status, body, expected) in [
        (403, json!({}), "upstream_error"),
        (429, json!({}), "upstream_error"),
        (200, json!({}), "invalid_upstream_response"),
        (503, json!({}), "upstream_error"),
    ] {
        let (url, worker) = mock_requests(vec![(status, body)], |_, request| {
            assert!(request.starts_with("GET /v2/serverInfo "));
            assert!(request.contains("GFNJWT test-access"));
            assert!(!request.contains("GFNPartnerJWT"));
        });
        let (service, path) = service(&url);
        assert_eq!(
            service
                .library_catalog(&json!({}), &json!({}))
                .unwrap_err()
                .code,
            expected
        );
        worker.join().unwrap();
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn library_401_renews_once_and_replays_with_the_same_owner_and_new_vpc() {
    let (url, worker) = mock_requests(
        vec![
            (200, json!({"requestStatus":{"serverId":"vpc-old"}})),
            (401, json!({})),
            (
                200,
                json!({"access_token":"renewed-access","expires_in":3600}),
            ),
            (
                200,
                json!({"sub":"account-a","email":"fixture@example.invalid"}),
            ),
            (200, json!({"requestStatus":{"serverId":"vpc-renewed"}})),
            (
                200,
                json!({"data":{"apps":{"items":[],"pageInfo":{"totalCount":0,"hasNextPage":false}}}}),
            ),
        ],
        |index, request| {
            if matches!(index, 0 | 1 | 4 | 5) {
                let expected = if index < 2 {
                    "test-access"
                } else {
                    "renewed-access"
                };
                assert!(request.contains(&format!("GFNJWT {expected}")));
            }
            if index == 1 {
                assert!(request.starts_with("POST /graphql "));
                assert!(request.contains("vpc-old"));
            }
            if index == 5 {
                assert!(request.starts_with("POST /graphql "));
                assert!(request.contains("vpc-renewed"));
            }
            if index == 2 {
                assert!(request.contains("client_id=test-client-id"));
            }
        },
    );
    let (service, path) = service(&url);
    let result = service.library_catalog(&json!({}), &json!({})).unwrap();
    assert_eq!(result["scope"]["generation"], 7);
    assert_eq!(result["scope"]["userId"], "account-a");
    assert!(!result.to_string().contains("renewed-access"));
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn second_401_is_terminal_and_never_loops_renewal() {
    let (url, worker) = mock_requests(
        vec![
            (
                200,
                json!({"access_token":"renewed-access","expires_in":3600}),
            ),
            (
                200,
                json!({"sub":"account-a","email":"fixture@example.invalid"}),
            ),
        ],
        |_, _| {},
    );
    let (service, path) = service(&url);
    let calls = AtomicUsize::new(0);
    let error = service
        .authenticated_read(|_, _| {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(ServiceError {
                code: "http_unauthorized",
                message: "Unauthorized fixture".into(),
            })
        })
        .unwrap_err();
    assert_eq!(error.code, "http_unauthorized");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn delayed_library_result_cannot_publish_after_account_replacement() {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (url, worker) = mock_requests(
        vec![
            (200, json!({"requestStatus":{"serverId":"vpc-a"}})),
            (
                200,
                json!({"data":{"apps":{"items":[],"pageInfo":{"hasNextPage":false}}}}),
            ),
        ],
        move |index, _| {
            if index == 1 {
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }
        },
    );
    let (service, path) = service(&url);
    std::thread::scope(|threads| {
        let read = threads.spawn(|| service.library_catalog(&json!({}), &json!({})));
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        {
            let mut state = service.state.lock().unwrap();
            state.session = Some(auth_fixture("account-b"));
            state.generation += 1;
        }
        release_tx.send(()).unwrap();
        assert_eq!(read.join().unwrap().unwrap_err().code, "stale_account");
    });
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn dynamic_nvidia_queue_route_does_not_require_discovery() {
    let (service, path) = service("http://127.0.0.1:1");
    let session = auth_fixture("account-a");
    let params = json!({"zone":"NP-NEW9-01","streamingBaseUrl":"https://np-new9-01.cloudmatchbeta.nvidiagrid.net/"});
    let settings = json!({"region":"https://saved.nvidiagrid.net/"});
    let (routed, effective) = service
        .scoped_session_route(&params, &settings, &session)
        .unwrap();
    assert_eq!(routed, params);
    assert_eq!(effective["region"], "");
    assert_eq!(settings["region"], "https://saved.nvidiagrid.net/");
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn dynamic_queue_route_rejects_mismatched_urls_malformed_ids_and_alliance() {
    let (url, worker) = mock_requests(
        vec![(
            200,
            json!({"requestStatus":{"serverId":"fixture"},"metaData":[]}),
        )],
        |_, request| {
            assert!(request.starts_with("GET /v2/serverInfo "));
        },
    );
    let (service, path) = service(&url);
    let mut session = auth_fixture("account-a");
    for (zone, base) in [
        (
            "NP-NEW9-01",
            "https://np-new9-02.cloudmatchbeta.nvidiagrid.net/",
        ),
        (
            "NP-NEW9-01",
            "https://np-new9-01.cloudmatchbeta.nvidiagrid.net.evil/",
        ),
        (
            "NP-NEW9-01",
            "https://user@np-new9-01.cloudmatchbeta.nvidiagrid.net/",
        ),
        (
            "NP-NEW9-01",
            "https://np-new9-01.cloudmatchbeta.nvidiagrid.net/path",
        ),
        (
            "NP-NEW9-01",
            "http://np-new9-01.cloudmatchbeta.nvidiagrid.net/",
        ),
        (
            "NP-NEW9-01.evil",
            "https://np-new9-01.evil.cloudmatchbeta.nvidiagrid.net/",
        ),
        (
            "NPA-NEW9-01",
            "https://npa-new9-01.cloudmatchbeta.nvidiagrid.net/",
        ),
    ] {
        let (routed, _) = service
            .scoped_session_route(
                &json!({"zone":zone,"streamingBaseUrl":base}),
                &json!({}),
                &session,
            )
            .unwrap();
        assert!(routed["streamingBaseUrl"].is_null(), "{base}");
    }
    session.provider.idp_id = "alliance".into();
    session.provider.code = "ALLIANCE".into();
    service.state.lock().unwrap().providers = vec![session.provider.clone()];
    let (routed, _) = service.scoped_session_route(&json!({"zone":"NP-NEW9-01","streamingBaseUrl":"https://np-new9-01.cloudmatchbeta.nvidiagrid.net/"}), &json!({}), &session).unwrap();
    assert!(routed["streamingBaseUrl"].is_null());
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn region_overrides_require_current_provider_membership_and_preserve_saved_preferences() {
    let (url, worker) = mock_requests(
        vec![(
            200,
            json!({"requestStatus":{"serverId":"alliance-vpc"},"metaData":[
                {"key":"gfn-regions","value":"Alliance region"},
                {"key":"Alliance region","value":"https://alliance-region.nvidiagrid.net/"},
                {"key":"Untrusted","value":"https://outside.invalid/"}
            ]}),
        )],
        |_, request| assert!(request.starts_with("GET /v2/serverInfo ")),
    );
    let (service, path) = service(&url);
    let mut session = auth_fixture("account-a");
    session.provider.idp_id = "alliance".into();
    session.provider.streaming_service_url = "https://alliance.nvidiagrid.net/".into();
    service.state.lock().unwrap().providers = vec![session.provider.clone()];
    let settings = json!({"region":"https://nvidia-region.nvidiagrid.net/","regionProviderIdpId":DEFAULT_IDP_ID});
    let (params, effective) = service
        .scoped_session_route(&json!({}), &settings, &session)
        .unwrap();
    assert!(params["streamingBaseUrl"].is_null());
    assert_eq!(effective["region"], "");
    let (params, _) = service
        .scoped_session_route(
            &json!({"streamingBaseUrl":"https://outside.invalid/"}),
            &settings,
            &session,
        )
        .unwrap();
    assert!(params["streamingBaseUrl"].is_null());
    assert_eq!(settings["region"], "https://nvidia-region.nvidiagrid.net/");
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn endpoint_validation_preserves_https_authority_constraints_for_partner_hosts() {
    for url in [
        "https://prod.cloudmatchbeta.nvidiagrid.net/",
        "https://provider.nvidiagrid.net/",
        "https://region.geforcenow.nvidiagrid.net/",
        "https://partner.example.com/",
    ] {
        assert!(trusted_streaming_base(url).is_ok());
    }
    for url in [
        "http://provider.nvidiagrid.net/",
        "https://user@provider.nvidiagrid.net/",
        "https://provider.nvidiagrid.net:8443/",
        "https://127.0.0.1/",
        "https://partner.example.com:8443/",
    ] {
        assert!(trusted_streaming_base(url).is_err(), "{url}");
    }
}

#[test]
fn authenticated_client_does_not_follow_redirects_with_credentials() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let directory = tempfile::tempdir().unwrap();
    let service = GfnService::new(directory.path().to_path_buf()).unwrap();
    let source = TcpListener::bind("127.0.0.1:0").unwrap();
    let target = TcpListener::bind("127.0.0.1:0").unwrap();
    target.set_nonblocking(true).unwrap();
    let source_url = format!("http://{}/original", source.local_addr().unwrap());
    let target_url = format!("http://{}/stolen", target.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = source.accept().unwrap();
        let mut buffer = [0_u8; 4096];
        let length = stream.read(&mut buffer).unwrap();
        assert!(String::from_utf8_lossy(&buffer[..length]).contains("GFNJWT secret-for-test"));
        write!(stream, "HTTP/1.1 302 Found\r\nLocation: {target_url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    let response = service
        .client
        .get(source_url)
        .header(AUTHORIZATION, "GFNJWT secret-for-test")
        .send()
        .unwrap();
    server.join().unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::FOUND);
    assert!(target.accept().is_err());
}

#[test]
fn preparation_uses_owned_context_and_rejects_old_generations_or_other_seats() {
    let (service, path) = service("http://127.0.0.1:1");
    let owner = auth_fixture("account-a");
    service.cloudmatch.seed_owned_session(json!({"sessionId":"seat-a","subSessionId":"sub-a","status":3,"rtspsEndpoints":["rtsps://owned.nvidiagrid.net:443"],"connectionInfo":[{"protocol":"RTSPS","host":"owned.nvidiagrid.net","port":443}]}));
    service.session_routing.lock().unwrap().active_owner = Some(
        ActiveSeatOwner::capture(owner.clone(), 7, &json!({"sessionId":"seat-a"}), None).unwrap(),
    );
    let params = json!({"session":{"sessionId":"seat-a","status":3,"connectionInfo":[{"host":"evil.invalid"}]}});
    let calls = AtomicUsize::new(0);
    let result = service
        .prepare_owned_stream(&params, |params| {
            calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(
                params["session"]["connectionInfo"][0]["host"],
                "owned.nvidiagrid.net"
            );
            Ok(params.clone())
        })
        .unwrap();
    assert_eq!(result["session"]["sessionId"], "seat-a");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        service
            .prepare_owned_stream(&json!({"session":{"sessionId":"other"}}), |_| panic!(
                "foreign seat prepared"
            ))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    service.state.lock().unwrap().generation += 1;
    let regained = service
        .prepare_owned_stream(&params, |params| Ok(params.clone()))
        .unwrap();
    assert_eq!(regained["scope"]["generation"], 8);
    assert_eq!(
        regained["session"]["connectionInfo"][0]["host"],
        "owned.nvidiagrid.net"
    );
    assert_eq!(
        service.check_scope(&owner, 7).unwrap_err().code,
        "stale_account"
    );
    service.state.lock().unwrap().session = Some(auth_fixture("account-b"));
    assert_eq!(
        service
            .prepare_owned_stream(&params, |_| panic!("foreign owner prepared"))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn alliance_webrtc_preparation_uses_only_the_owned_transport_and_endpoint() {
    let (service, path) = service("http://127.0.0.1:1");
    let mut owner = auth_fixture("account-a");
    owner.provider.idp_id = "alliance-provider".into();
    owner.provider.code = "ALLIANCE".into();
    service.state.lock().unwrap().session = Some(owner.clone());
    let owned = json!({"sessionId":"seat-a","status":3,"transportMode":"webrtc",
        "signalingUrl":"wss://owned.nvidiagrid.net/nvst/",
        "connectionInfo":[{"usage":14,"appLevelProtocol":4,"ip":"owned.nvidiagrid.net","port":443,"resourcePath":"/nvst/"}]});
    service.cloudmatch.seed_owned_session(owned.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(owner.clone(), 7, &owned, None).unwrap());
    let forged = json!({"session":{"sessionId":"seat-a","transportMode":"nvst","signalingUrl":"wss://evil.invalid/"}});
    let prepared = service
        .prepare_owned_stream(&forged, |params| Ok(params.clone()))
        .unwrap();
    assert_eq!(prepared["session"]["transportMode"], "webrtc");
    assert_eq!(prepared["session"]["signalingUrl"], owned["signalingUrl"]);
    let mut missing = owned.clone();
    missing["connectionInfo"] = json!([{ "usage":2,"ip":"owned.nvidiagrid.net","port":322 }]);
    service.cloudmatch.seed_owned_session(missing);
    assert_eq!(
        service
            .prepare_owned_stream(&forged, |_| panic!("invalid endpoint prepared"))
            .unwrap_err()
            .code,
        "session_endpoint_missing"
    );
    service.cloudmatch.seed_owned_session(owned.clone());
    owner.provider = LoginProvider::default_nvidia();
    service.state.lock().unwrap().session = Some(owner.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(owner, 7, &owned, None).unwrap());
    let prepared = service
        .prepare_owned_stream(&forged, |params| Ok(params.clone()))
        .unwrap();
    assert_eq!(prepared["session"]["transportMode"], "webrtc");
    assert_eq!(prepared["session"]["signalingUrl"], owned["signalingUrl"]);
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn original_identity_regains_each_exact_seat_operation_after_generation_changes() {
    for transition in ["switch-back", "clear-cache", "relogin"] {
        for operation in ["get", "poll", "prepare", "claim", "ad", "stop"] {
            let payload = json!({"requestStatus":{"statusCode":1},"session":{
                "sessionId":"seat-a","subSessionId":"sub-a","status":2,
                "connectionInfo":[{"usage":16,"ip":"owned.nvidiagrid.net","port":443}]
            }});
            let responses = match operation {
                "poll" | "ad" => vec![(200, payload.clone())],
                "claim" => vec![(200, payload.clone()), (200, payload)],
                "stop" => vec![(204, json!({}))],
                _ => vec![],
            };
            let (url, worker) = mock_requests(responses, |_, request| {
                assert!(request.contains(" /v2/session/seat-a"));
                assert!(request.contains("GFNJWT test-access"));
                assert!(!request.contains("foreign-access"));
                assert!(!request.contains("forged.nvidiagrid.net"));
            });
            let (mut service, path) = service(&url);
            let owner = auth_fixture("account-a");
            service.vault.save(&owner).unwrap();
            let mut foreign = auth_fixture("account-b");
            foreign.tokens.access_token = "foreign-access".into();
            service.vault.save(&foreign).unwrap();
            service
                .cloudmatch
                .set_test_control_base(url::Url::parse(&url).unwrap());
            let seat = json!({"sessionId":"seat-a","subSessionId":"sub-a","status":3,
                "streamingBaseUrl":"https://owned.nvidiagrid.net/","zone":"owned.nvidiagrid.net",
                "rtspsEndpoints":["rtsps://owned.nvidiagrid.net:443"],
                "connectionInfo":[{"protocol":"RTSPS","host":"owned.nvidiagrid.net","port":443}]
            });
            service.cloudmatch.seed_owned_session(seat.clone());
            service.session_routing.lock().unwrap().active_owner =
                Some(ActiveSeatOwner::capture(owner.clone(), 7, &seat, None).unwrap());
            match transition {
                "switch-back" => {
                    service
                        .switch_account(&json!({"userId":"account-b"}))
                        .unwrap();
                    assert!(service.active_session().unwrap()["session"].is_null());
                    let params = json!({"sessionId":"seat-a"});
                    assert_eq!(
                        service.claim_session(&params, &json!({})).unwrap_err().code,
                        "session_owner_mismatch"
                    );
                    assert_eq!(
                        service.report_session_ad(&params).unwrap_err().code,
                        "session_owner_mismatch"
                    );
                    assert_eq!(
                        service
                            .prepare_owned_stream(&json!({"session":params}), |_| panic!(
                                "foreign owner prepared"
                            ))
                            .unwrap_err()
                            .code,
                        "session_owner_mismatch"
                    );
                    service
                        .switch_account(&json!({"userId":"account-a"}))
                        .unwrap();
                }
                "clear-cache" => {
                    service.clear_cache();
                }
                "relogin" => {
                    service
                        .state
                        .lock()
                        .unwrap()
                        .attempts
                        .insert("relogin".into(), pending_attempt(Some(owner.clone())));
                    service
                        .complete_device_login(&json!({"attemptId":"relogin"}))
                        .unwrap();
                }
                _ => unreachable!(),
            }
            let generation = service.state.lock().unwrap().generation;
            assert!(generation > 7);
            assert_eq!(
                service.check_scope(&owner, 7).unwrap_err().code,
                "stale_account"
            );
            let params = json!({"sessionId":"seat-a","streamingBaseUrl":"https://forged.nvidiagrid.net/","action":"start","adId":"fixture"});
            let result = match operation {
                "get" => service.active_session(),
                "poll" => service.poll_session(&params),
                "prepare" => service.prepare_owned_stream(&json!({"session":params}), |params| {
                    assert_eq!(
                        params["session"]["connectionInfo"][0]["host"],
                        "owned.nvidiagrid.net"
                    );
                    assert_eq!(params["session"]["ownerScope"]["generation"], generation);
                    Ok(json!({"context":{}}))
                }),
                "claim" => service.claim_session(&params, &json!({})),
                "ad" => service.report_session_ad(&params),
                "stop" => service.stop_session(&params, &json!({})),
                _ => unreachable!(),
            }
            .unwrap_or_else(|error| panic!("{transition}/{operation}: {error:?}"));
            assert_eq!(
                result["scope"]["generation"], generation,
                "{transition}/{operation}"
            );
            assert_eq!(result["scope"]["userId"], "account-a");
            if operation != "stop" {
                assert_eq!(
                    service
                        .session_routing
                        .lock()
                        .unwrap()
                        .active_owner
                        .as_ref()
                        .unwrap()
                        .last_published_generation,
                    generation
                );
            }
            worker.join().unwrap();
            std::fs::remove_dir_all(path).unwrap();
        }
    }
}

#[test]
fn durable_seat_republication_does_not_renew_allocation_receipt_authority() {
    let mut responses = launch_metadata();
    responses.extend([
        (200, json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"fresh-seat","status":1}})),
        (204, json!({})),
    ]);
    let (url, worker) = mock_requests(responses, |index, request| {
        if index == 7 {
            assert!(request.starts_with("DELETE /v2/session/fresh-seat "));
        }
    });
    let (mut service, path) = service(&url);
    {
        let mut state = service.state.lock().unwrap();
        state.providers = vec![auth_fixture("account-a").provider];
        state.providers_expires = Some(Instant::now() + Duration::from_secs(60));
    }
    service
        .cloudmatch
        .set_test_control_base(url::Url::parse(&url).unwrap());
    service
        .create_session(&launch_params("123"), &json!({}), |settings| {
            Ok(settings.clone())
        })
        .unwrap();
    service.clear_cache();
    assert_eq!(service.active_session().unwrap()["scope"]["generation"], 8);
    assert_eq!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .as_ref()
            .unwrap()
            .allocation_generation,
        Some(7)
    );
    assert_eq!(
        service.finish_session_create("fresh-seat", true).unwrap(),
        SessionCreateOutcome::Cleaned
    );
    assert!(service.cloudmatch.active()["session"].is_null());
    assert!(
        service
            .session_routing
            .lock()
            .unwrap()
            .active_owner
            .is_none()
    );
    worker.join().unwrap();
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn rediscovery_stays_generation_fenced_and_same_user_other_provider_cannot_manage_seat() {
    let (service, path) = service("http://127.0.0.1:1");
    let owner = auth_fixture("account-a");
    let seat = json!({"sessionId":"seat-a","status":3});
    service
        .cloudmatch
        .seed_discovered_sessions(std::slice::from_ref(&seat));
    service.session_routing.lock().unwrap().discovery_owner =
        Some((owner.provider.idp_id.clone(), owner.user.user_id.clone(), 7));
    service.clear_cache();
    assert_eq!(
        service.claim_session(&seat, &json!({})).unwrap_err().code,
        "session_owner_mismatch"
    );
    service.cloudmatch.seed_owned_session(seat.clone());
    service.session_routing.lock().unwrap().active_owner =
        Some(ActiveSeatOwner::capture(owner.clone(), 7, &seat, None).unwrap());
    service
        .state
        .lock()
        .unwrap()
        .session
        .as_mut()
        .unwrap()
        .provider
        .idp_id = "other-provider".into();
    assert!(service.active_session().unwrap()["session"].is_null());
    assert_eq!(
        service.claim_session(&seat, &json!({})).unwrap_err().code,
        "session_owner_mismatch"
    );
    assert_eq!(
        service.report_session_ad(&seat).unwrap_err().code,
        "session_owner_mismatch"
    );
    assert_eq!(
        service
            .prepare_owned_stream(&json!({"session":seat}), |_| panic!(
                "foreign provider prepared"
            ))
            .unwrap_err()
            .code,
        "session_owner_mismatch"
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn delayed_poll_fences_ordinary_results_but_preserves_exact_seat_termination() {
    for foreign_selected in [false, true] {
        for status in [2, 7, 404] {
            let (entered_tx, entered_rx) = std::sync::mpsc::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let payload = json!({"requestStatus":{"statusCode":1},"session":{"sessionId":"seat-a","status":status}});
            let (url, worker) = mock_requests(
                vec![(if status == 404 { 404 } else { 200 }, payload)],
                move |_, request| {
                    assert!(request.contains(" /v2/session/seat-a "));
                    assert!(request.contains("GFNJWT test-access"));
                    assert!(!request.contains("foreign-access"));
                    entered_tx.send(()).unwrap();
                    release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                },
            );
            let (mut service, path) = service(&url);
            let owner = auth_fixture("account-a");
            let seat = json!({"sessionId":"seat-a","status":3});
            service
                .cloudmatch
                .set_test_control_base(url::Url::parse(&url).unwrap());
            service.cloudmatch.seed_owned_session(seat.clone());
            service.session_routing.lock().unwrap().active_owner =
                Some(ActiveSeatOwner::capture(owner, 7, &seat, None).unwrap());
            if foreign_selected {
                let mut foreign = auth_fixture("account-b");
                foreign.tokens.access_token = "foreign-access".into();
                service.vault.save(&foreign).unwrap();
                service
                    .switch_account(&json!({"userId":"account-b"}))
                    .unwrap();
            }
            std::thread::scope(|threads| {
                let poll = threads.spawn(|| service.poll_session(&json!({"sessionId":"seat-a"})));
                entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                service.clear_cache();
                release_tx.send(()).unwrap();
                let result = poll.join().unwrap();
                if status == 2 && !foreign_selected {
                    assert_eq!(result.unwrap_err().code, "stale_account");
                } else {
                    let result = result.unwrap();
                    assert_eq!(result["scope"]["generation"], 7);
                    assert_eq!(result["scope"]["userId"], "account-a");
                    if status != 2 {
                        let termination = if status == 7 {
                            &result["session"]["termination"]
                        } else {
                            &result["termination"]
                        };
                        assert_eq!(termination["sessionId"], "seat-a");
                        assert_eq!(termination["resumable"], false);
                        assert!(service.cloudmatch.active()["session"].is_null());
                        assert!(
                            service
                                .session_routing
                                .lock()
                                .unwrap()
                                .active_owner
                                .is_none()
                        );
                    }
                }
            });
            worker.join().unwrap();
            std::fs::remove_dir_all(path).unwrap();
        }
    }
}

#[test]
fn digevo_unreachable_discovery_endpoint_falls_back_to_latam_west() {
    let stale = LoginProvider {
        idp_id: PROVIDER_FALLBACKS[0].idp_id.to_owned(),
        code: "DIG".to_owned(),
        display_name: "Digevo".to_owned(),
        streaming_service_url: "https://prod.DIG.geforcenow.nvidiagrid.net/".to_owned(),
        priority: 10,
    };
    // NXDOMAIN (out of footprint, no VPN): use the verified regional fallback.
    assert_eq!(
        effective_provider_url_with(&stale, |_| false),
        "https://latam-west.dig.geforcenow.nvidiagrid.net/"
    );
    // Reachable (VPN / in footprint): keep the geo-steered discovery endpoint.
    assert_eq!(
        effective_provider_url_with(&stale, |_| true),
        "https://prod.DIG.geforcenow.nvidiagrid.net/"
    );
    // Non-Digevo providers and already-regional Digevo URLs are untouched.
    let nvidia = LoginProvider::default_nvidia();
    assert_eq!(
        effective_provider_url_with(&nvidia, |_| false),
        "https://prod.cloudmatchbeta.nvidiagrid.net/"
    );
    let current = LoginProvider {
        streaming_service_url: "https://latam-west.dig.geforcenow.nvidiagrid.net/".to_owned(),
        ..stale
    };
    assert_eq!(
        effective_provider_url_with(&current, |_| false),
        "https://latam-west.dig.geforcenow.nvidiagrid.net/"
    );
}

#[test]
fn only_alliance_server_info_dns_failures_explain_the_home_network_requirement() {
    struct Unresolved;
    impl reqwest::dns::Resolve for Unresolved {
        fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
            Box::pin(std::future::ready(Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such host",
            )
            .into())))
        }
    }
    let unresolved = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .dns_resolver(std::sync::Arc::new(Unresolved))
        .build()
        .unwrap();
    let direct = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let refused = format!("http://{}/v2/serverInfo", closed.local_addr().unwrap());
    drop(closed);
    let partner = "https://prod.partner.geforcenow.nvidiagrid.net/v2/serverInfo".to_owned();
    let home_network = "Zain can only be reached from inside its home country and network. Turn off any VPN, proxy or custom DNS (such as 1.1.1.1 or 8.8.8.8) and try again. Details: ";
    type Read = fn(&GfnService) -> Result<Value, ServiceError>;
    let reads: [(Read, &str); 4] = [
        (
            |service| service.library_catalog(&json!({}), &json!({})),
            "Server info failed",
        ),
        (
            |service| service.subscription(&json!({})),
            "Server info failed",
        ),
        (
            |service| service.catalog_favorites(&json!({})),
            "Store server info failed",
        ),
        (
            |service| service.regions(&json!({})),
            "Region discovery failed",
        ),
    ];
    for (idp_id, client, server_info, stage, prefix) in [
        ("zain-idp", &unresolved, &partner, "dns", home_network),
        (DEFAULT_IDP_ID, &unresolved, &partner, "dns", ""),
        ("zain-idp", &direct, &refused, "connect", ""),
    ] {
        for (read, context) in reads {
            let (mut service, path) = test_service("http://unused.invalid");
            service.client = client.clone();
            service.endpoints.server_info = Some(server_info.clone());
            let mut session = auth_fixture("account-a");
            session.provider.idp_id = idp_id.into();
            session.provider.code = "ZAI".into();
            session.provider.display_name = "Zain".into();
            let mut state = service.state.lock().unwrap();
            state.providers = vec![session.provider.clone()];
            state.session = Some(session);
            state.generation = 7;
            state.restore_attempted = true;
            drop(state);
            let error = read(&service).unwrap_err();
            assert_eq!(error.code, "network_error");
            assert_eq!(
                error.message,
                format!("{prefix}{context}: error sending request ({stage})")
            );
            std::fs::remove_dir_all(path).ok();
        }
    }
}
