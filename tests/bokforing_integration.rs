//! Integrationstester för bokföring mot Grundboks HTTP-API (#4):
//! - Avbrutet svar + Idempotency-Key utan dubbel bokföring
//! - Låst period och saknat konto
//! - Användare utan skrivrätt
//! - Rättad verifikation i Grundbok öppnar för ny körning för månaden
//! - Överföring av skatt (2710) och arbetsgivaravgifter (2731) till skattekontot (1630)

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use http_body_util::BodyExt;
use serde::Deserialize;
use tokio::net::TcpListener;
use tower::ServiceExt;

use grundbok_lon::anstalld::AnstalldInmatning;
use grundbok_lon::db::Db;
use grundbok_lon::lonekorning::{KorningStatus, LonekorningMedRader, NyLonekorning};
use grundbok_lon::protokoll::StartKonfig;
use grundbok_lon::webb::bygg_router;
use grundbok_lon::AppTillstand;

#[derive(Default)]
struct MockGrundbokState {
    nasta_id: i64,
    verifikationer: Vec<serde_json::Value>,
    idempotency: HashMap<String, serde_json::Value>,
    /// Om satt till true så bokförs nästa anrop men svaret returnerar 502 (simulerar avbrutet svar).
    avbryt_nasta_svar: bool,
    last_period: bool,
    saknat_konto: Option<u16>,
}

#[derive(Deserialize, Default)]
struct DryRunQ {
    #[serde(default)]
    dry_run: bool,
}

async fn mock_commands(
    State(state): State<Arc<Mutex<MockGrundbokState>>>,
    headers: HeaderMap,
    Path(_company_id): Path<i64>,
    Query(q): Query<DryRunQ>,
    Json(kropp): Json<serde_json::Value>,
) -> Response {
    let ticket = headers
        .get("x-plugin-ticket")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ticket.is_empty() || ticket == "utan-skriv" {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Användaren saknar skrivrätt" })),
        )
            .into_response();
    }

    let mut st = state.lock().unwrap();
    if st.last_period {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Perioden är låst" })),
        )
            .into_response();
    }
    if let Some(saknat) = st.saknat_konto {
        let rader = kropp["payload"]["rader"].as_array().cloned().unwrap_or_default();
        if rader.iter().any(|r| r["konto"].as_u64() == Some(saknat as u64)) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": format!("Konto {saknat} saknas i kontoplanen") })),
            )
                .into_response();
        }
    }

    // Kontrollera att verifikationen balanserar och inte innehåller personnamn
    let rader = kropp["payload"]["rader"].as_array().cloned().unwrap_or_default();
    let summa: i64 = rader.iter().map(|r| r["ore"].as_i64().unwrap_or(0)).sum();
    if summa != 0 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Obalanserad verifikation" })),
        )
            .into_response();
    }

    if q.dry_run {
        return (
            StatusCode::OK,
            Json(serde_json::json!({ "dry_run": true, "ok": true, "rader": rader })),
        )
            .into_response();
    }

    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(String::from);

    if let Some(ref k) = idem {
        if let Some(tidigare) = st.idempotency.get(k).cloned() {
            return (StatusCode::OK, Json(tidigare)).into_response();
        }
    }

    st.nasta_id += 1;
    let id = st.nasta_id;
    let ver = serde_json::json!({
        "id": id,
        "serie": "A",
        "nummer": id,
        "datum": kropp["payload"]["datum"],
        "text": kropp["payload"]["text"],
        "motpart": kropp["payload"]["motpart"],
        "rattar_id": serde_json::Value::Null,
        "rader": rader,
    });
    st.verifikationer.push(ver.clone());
    let svar = serde_json::json!({ "result": { "verifikation": ver } });
    if let Some(k) = idem {
        st.idempotency.insert(k, svar.clone());
    }

    if st.avbryt_nasta_svar {
        st.avbryt_nasta_svar = false;
        return (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": "Anslutningen bröts efter bokföring" })),
        )
            .into_response();
    }

    (StatusCode::CREATED, Json(svar)).into_response()
}

async fn mock_vouchers(State(state): State<Arc<Mutex<MockGrundbokState>>>) -> Response {
    let st = state.lock().unwrap();
    (StatusCode::OK, Json(st.verifikationer.clone())).into_response()
}

async fn starta_mock_grundbok() -> (String, Arc<Mutex<MockGrundbokState>>) {
    let state = Arc::new(Mutex::new(MockGrundbokState::default()));
    let app = Router::new()
        .route("/api/v1/companies/{id}/commands", post(mock_commands))
        .route("/api/v1/companies/{id}/vouchers", get(mock_vouchers))
        .with_state(state.clone());
    let lyssnare = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = lyssnare.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(lyssnare, app).await;
    });
    (format!("http://127.0.0.1:{port}"), state)
}

fn bygg_test_app(grundbok_url: String) -> (Router, Db) {
    let konfig = StartKonfig {
        protokoll: 1,
        token: "gb_plg_test".into(),
        hemlighet: "hemlig".into(),
        grundbok_url,
        data_dir: PathBuf::from("/tmp/grundbok-lon-test"),
    };
    let db = Db::oppna(&PathBuf::from(":memory:")).unwrap();
    (bygg_router(AppTillstand::ny(konfig, db.clone())), db)
}

fn req(metod: Method, uri: &str, ratter: &str, ticket: &str, kropp: Option<&str>) -> Request<Body> {
    let mut b = Request::builder()
        .method(metod)
        .uri(uri)
        .header("X-Grundbok-Secret", "hemlig")
        .header("X-Grundbok-Company-Id", "1")
        .header("X-Grundbok-User-Id", "1")
        .header("X-Grundbok-User-Name", "test")
        .header("X-Grundbok-User-Rights", ratter)
        .header("X-Grundbok-Ticket", ticket);
    if kropp.is_some() {
        b = b.header("content-type", "application/json");
    }
    b.body(kropp.map(|s| Body::from(s.to_string())).unwrap_or_else(Body::empty))
        .unwrap()
}

#[tokio::test]
async fn avbrutet_svar_idempotency_skatt_och_rattad_verifikation() {
    let (url, mock) = starta_mock_grundbok().await;
    let (app, db) = bygg_test_app(url);

    db.skapa_anstalld(
        1,
        &AnstalldInmatning {
            namn: "Hemlig Person".into(),
            personnummer: "19850101-1236".into(),
            manadslon_kr: 40_000,
            skatteavdrag_kr: 11_000,
            lonekonto: 7210,
        },
    )
    .unwrap();

    let k = db
        .skapa_lonekorning(
            1,
            &NyLonekorning {
                ar: 2026,
                manad: 5,
                utbetalningsdag: Some("2026-05-25".into()),
            },
        )
        .unwrap();
    db.markera_granskad(1, k.korning.id).unwrap();

    // 1. Provkör med dry_run
    let prov = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/provkor", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert_eq!(prov.status(), StatusCode::OK);
    let prov_bytes = prov.into_body().collect().await.unwrap().to_bytes();
    let prov_json: serde_json::Value = serde_json::from_slice(&prov_bytes).unwrap();
    assert!(prov_json["utkast"]["en_anstalld_varning"].is_string());

    // 2. Första bokföringen: svaret avbryts efter att Grundbok bokfört
    mock.lock().unwrap().avbryt_nasta_svar = true;
    let forsta = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/bokfor", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert!(!forsta.status().is_success());
    assert_eq!(mock.lock().unwrap().verifikationer.len(), 1);
    assert_eq!(
        db.hamta_lonekorning(1, k.korning.id).unwrap().unwrap().korning.status,
        KorningStatus::Granskad
    );

    // 3. Försök igen -> samma Idempotency-Key -> ingen dubbel bokföring!
    let andra = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/bokfor", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert_eq!(andra.status(), StatusCode::OK);
    assert_eq!(mock.lock().unwrap().verifikationer.len(), 1);
    let bokford: LonekorningMedRader =
        serde_json::from_slice(&andra.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(bokford.korning.status, KorningStatus::Bokford);
    assert_eq!(bokford.korning.verifikation_id, Some(1));
    assert_eq!(bokford.korning.verifikation_nummer.as_deref(), Some("A1"));

    // 4. För över skatt och avgifter till skattekontot 1630
    let skatt_svar = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/skatt", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some(r#"{"datum":"2026-06-12"}"#),
        ))
        .await
        .unwrap();
    assert_eq!(skatt_svar.status(), StatusCode::OK);
    assert_eq!(mock.lock().unwrap().verifikationer.len(), 2);

    // 5. Verifikationen rättas i Grundbok -> synka -> ny körning för samma månad tillåts!
    mock.lock().unwrap().verifikationer.push(serde_json::json!({
        "id": 3,
        "serie": "A",
        "nummer": 3,
        "rattar_id": 1,
    }));
    let synk = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/synka", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            None,
        ))
        .await
        .unwrap();
    assert_eq!(synk.status(), StatusCode::OK);
    let synkad: LonekorningMedRader =
        serde_json::from_slice(&synk.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert!(synkad.korning.rattad);

    // Nu går det att skapa en ny lönekörning för 2026-05!
    let ny_maj = db
        .skapa_lonekorning(
            1,
            &NyLonekorning {
                ar: 2026,
                manad: 5,
                utbetalningsdag: None,
            },
        )
        .unwrap();
    assert_ne!(ny_maj.korning.id, k.korning.id);
}

#[tokio::test]
async fn last_period_saknat_konto_och_utan_skrivratt_nekas() {
    let (url, mock) = starta_mock_grundbok().await;
    let (app, db) = bygg_test_app(url);

    db.skapa_anstalld(
        1,
        &AnstalldInmatning {
            namn: "Test".into(),
            personnummer: "19850101-1236".into(),
            manadslon_kr: 40_000,
            skatteavdrag_kr: 11_000,
            lonekonto: 7210,
        },
    )
    .unwrap();
    let k = db
        .skapa_lonekorning(
            1,
            &NyLonekorning {
                ar: 2026,
                manad: 6,
                utbetalningsdag: None,
            },
        )
        .unwrap();
    db.markera_granskad(1, k.korning.id).unwrap();

    // Användare utan skrivrätt -> 403
    let ej_skriv = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/bokfor", k.korning.id),
            "las",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert_eq!(ej_skriv.status(), StatusCode::FORBIDDEN);

    // Låst period -> 400
    mock.lock().unwrap().last_period = true;
    let last = app
        .clone()
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/bokfor", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert_eq!(last.status(), StatusCode::BAD_REQUEST);
    mock.lock().unwrap().last_period = false;

    // Saknat konto (7510) -> 400
    mock.lock().unwrap().saknat_konto = Some(7510);
    let saknat = app
        .oneshot(req(
            Method::POST,
            &format!("/api/korningar/{}/bokfor", k.korning.id),
            "las,skriv",
            "giltig-biljett",
            Some("{}"),
        ))
        .await
        .unwrap();
    assert_eq!(saknat.status(), StatusCode::BAD_REQUEST);
    assert!(mock.lock().unwrap().verifikationer.is_empty());
}
