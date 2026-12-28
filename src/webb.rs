//! HTTP-server för pluginet: hemlighetskontroll och startsida.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;

use crate::protokoll::{hemlighet_stammer, AnropKontext};
use crate::AppTillstand;

/// Bygger HTTP-routern där varje anrop kräver rätt `X-Grundbok-Secret`.
pub fn bygg_router(tillstand: AppTillstand) -> Router {
    Router::new()
        .route("/", get(startsida))
        .route("/index.html", get(startsida))
        .route("/health", get(halsa))
        .layer(middleware::from_fn_with_state(
            tillstand.clone(),
            krav_hemlighet,
        ))
        .with_state(tillstand)
}

async fn krav_hemlighet(
    State(tillstand): State<AppTillstand>,
    req: Request,
    next: Next,
) -> Response {
    let mottagen = req
        .headers()
        .get("x-grundbok-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if !hemlighet_stammer(&tillstand.konfig.hemlighet, mottagen) {
        return (StatusCode::UNAUTHORIZED, "Obehörigt anrop").into_response();
    }

    next.run(req).await
}

async fn startsida(headers: HeaderMap) -> Html<String> {
    let kontext = AnropKontext::fran_headers(&headers);
    let version = env!("CARGO_PKG_VERSION");

    let anvandare_rad = kontext
        .anvandarnamn
        .as_deref()
        .map(|namn| format!("<p class=\"meta\">Inloggad som {}</p>", escapa_html(namn)))
        .unwrap_or_default();

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="sv">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Grundbok Lön</title>
  <style>
    :root {{
      color-scheme: light dark;
      --bg: #ffffff;
      --fg: #1f2328;
      --muted: #59636e;
      --border: #d0d7de;
      --card: #f6f8fa;
    }}
    @media (prefers-color-scheme: dark) {{
      :root {{
        --bg: #0d1117;
        --fg: #e6edf3;
        --muted: #8b949e;
        --border: #30363d;
        --card: #161b22;
      }}
    }}
    body {{
      margin: 0;
      padding: 1.5rem;
      font-family: system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
      background: var(--bg);
      color: var(--fg);
      line-height: 1.5;
    }}
    main {{
      max-width: 48rem;
      margin: 0 auto;
    }}
    h1 {{
      margin: 0 0 0.5rem 0;
      font-size: 1.5rem;
    }}
    .kort {{
      margin-top: 1rem;
      padding: 1.25rem;
      background: var(--card);
      border: 1px solid var(--border);
      border-radius: 8px;
    }}
    .meta {{
      color: var(--muted);
      font-size: 0.875rem;
      margin: 0.25rem 0 0 0;
    }}
  </style>
</head>
<body>
  <main>
    <h1>Lön</h1>
    <p class="meta">Grundbok Lön {version}</p>
    {anvandare_rad}
    <section class="kort">
      <p>Pluginet är installerat och igång. Här visas anställda och lönekörningar när de har lagts till.</p>
    </section>
  </main>
</body>
</html>
"#
    );

    Html(html)
}

#[derive(Serialize)]
struct HalsaSvar {
    status: &'static str,
    namn: &'static str,
    version: &'static str,
    schema_version: i64,
}

async fn halsa(State(tillstand): State<AppTillstand>) -> impl IntoResponse {
    match tillstand.db.schema_version() {
        Ok(schema_version) => (
            StatusCode::OK,
            Json(HalsaSvar {
                status: "ok",
                namn: "lon",
                version: env!("CARGO_PKG_VERSION"),
                schema_version,
            }),
        )
            .into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "Databasfel").into_response(),
    }
}

fn escapa_html(s: &str) -> String {
    let mut ut = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => ut.push_str("&amp;"),
            '<' => ut.push_str("&lt;"),
            '>' => ut.push_str("&gt;"),
            '"' => ut.push_str("&quot;"),
            '\'' => ut.push_str("&#39;"),
            _ => ut.push(c),
        }
    }
    ut
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::protokoll::StartKonfig;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::path::PathBuf;
    use tower::ServiceExt;

    fn test_router() -> Router {
        let konfig = StartKonfig {
            protokoll: 1,
            token: "gb_plg_test".into(),
            hemlighet: "delad-hemlighet".into(),
            grundbok_url: "http://127.0.0.1:8100".into(),
            data_dir: PathBuf::from("/tmp/test-lon"),
        };
        let db = Db::i_minnet().unwrap();
        bygg_router(AppTillstand::ny(konfig, db))
    }

    #[tokio::test]
    async fn nekar_anrop_utan_eller_med_fel_hemlighet() {
        let app = test_router();

        let svar_utan = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(svar_utan.status(), StatusCode::UNAUTHORIZED);

        let svar_fel = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("X-Grundbok-Secret", "fel-hemlighet")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(svar_fel.status(), StatusCode::UNAUTHORIZED);

        let svar_health_utan = app
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(svar_health_utan.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn visar_startsida_och_halsa_med_ratt_hemlighet() {
        let app = test_router();

        let svar = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("X-Grundbok-Secret", "delad-hemlighet")
                    .header("X-Grundbok-User-Name", "anna<script>")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(svar.status(), StatusCode::OK);
        let kropp = svar.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8(kropp.to_vec()).unwrap();
        assert!(text.contains("<h1>Lön</h1>"));
        assert!(text.contains("anna&lt;script&gt;"));
        assert!(!text.contains("<script>"));

        let halsa_svar = app
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .header("X-Grundbok-Secret", "delad-hemlighet")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(halsa_svar.status(), StatusCode::OK);
        let kropp = halsa_svar.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&kropp).unwrap();
        assert_eq!(json["status"], "ok");
        assert_eq!(json["namn"], "lon");
        assert_eq!(json["schema_version"], 1);
    }
}
