//! HTTP-server för pluginet: hemlighetskontroll, behörighet, startsida och anställda.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};

use crate::anstalld::{Anstalld, AnstalldFel, AnstalldInmatning};
use crate::protokoll::{hemlighet_stammer, AnropKontext};
use crate::AppTillstand;

/// Bygger HTTP-routern där varje anrop kräver rätt `X-Grundbok-Secret`.
pub fn bygg_router(tillstand: AppTillstand) -> Router {
    Router::new()
        .route("/", get(startsida))
        .route("/index.html", get(startsida))
        .route("/anstallda", post(form_skapa_anstalld))
        .route("/anstallda/{id}/redigera", get(redigera_anstalld_sida))
        .route("/anstallda/{id}", post(form_uppdatera_anstalld))
        .route("/anstallda/{id}/avsluta", post(form_avsluta_anstalld))
        .route("/anstallda/{id}/ta-bort", post(form_ta_bort_anstalld))
        .route(
            "/api/anstallda",
            get(api_lista_anstallda).post(api_skapa_anstalld),
        )
        .route(
            "/api/anstallda/{id}",
            get(api_hamta_anstalld)
                .put(api_uppdatera_anstalld)
                .delete(api_ta_bort_anstalld),
        )
        .route("/api/anstallda/{id}/avsluta", post(api_avsluta_anstalld))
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

struct BehorigtAnrop {
    foretag_id: i64,
    kontext: AnropKontext,
}

/// Kontrollerar att användaren har rättigheten `skriv` och att `X-Grundbok-Company-Id` finns.
#[allow(clippy::result_large_err)]
fn kontrollera_skriv_och_foretag(
    headers: &HeaderMap,
    som_html: bool,
) -> Result<BehorigtAnrop, Response> {
    let kontext = AnropKontext::fran_headers(headers);
    if !kontext.har_skrivratt() {
        let meddelande =
            "Behörighet saknas. Bara användare med rättigheten skriv kan se anställda och löner.";
        if som_html {
            return Err((
                StatusCode::FORBIDDEN,
                Html(rendera_sida(
                    "Behörighet saknas",
                    &format!("<section class=\"kort\"><p class=\"fel\">{meddelande}</p></section>"),
                    &kontext,
                )),
            )
                .into_response());
        }
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "fel": meddelande })),
        )
            .into_response());
    }
    let Some(foretag_id) = kontext.foretag_id else {
        let meddelande = "Företags-id saknas i anropet.";
        if som_html {
            return Err((
                StatusCode::BAD_REQUEST,
                Html(rendera_sida(
                    "Ogiltigt anrop",
                    &format!("<section class=\"kort\"><p class=\"fel\">{meddelande}</p></section>"),
                    &kontext,
                )),
            )
                .into_response());
        }
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "fel": meddelande })),
        )
            .into_response());
    };
    Ok(BehorigtAnrop {
        foretag_id,
        kontext,
    })
}

fn fel_till_api_svar(fel: AnstalldFel) -> Response {
    let status = match fel {
        AnstalldFel::Validering(_) => StatusCode::BAD_REQUEST,
        AnstalldFel::HittadesInte => StatusCode::NOT_FOUND,
        AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
        AnstalldFel::Databas(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(serde_json::json!({ "fel": fel.to_string() }))).into_response()
}

// ---------------------------------------------------------------------------
// JSON API
// ---------------------------------------------------------------------------

async fn api_lista_anstallda(State(tillstand): State<AppTillstand>, headers: HeaderMap) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.lista_anstallda(anrop.foretag_id) {
        Ok(lista) => (StatusCode::OK, Json(lista)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_hamta_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.hamta_anstalld(anrop.foretag_id, id) {
        Ok(Some(a)) => (StatusCode::OK, Json(a)).into_response(),
        Ok(None) => fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_skapa_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Json(inmatning): Json<AnstalldInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.skapa_anstalld(anrop.foretag_id, &inmatning) {
        Ok(a) => (StatusCode::CREATED, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(inmatning): Json<AnstalldInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .uppdatera_anstalld(anrop.foretag_id, id, &inmatning)
    {
        Ok(a) => (StatusCode::OK, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_avsluta_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.avsluta_anstalld(anrop.foretag_id, id) {
        Ok(a) => (StatusCode::OK, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_ta_bort_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.ta_bort_anstalld(anrop.foretag_id, id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

// ---------------------------------------------------------------------------
// HTML-gränssnitt (serverrenderat för Grundboks isolerade iframe)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AnstalldFormular {
    namn: String,
    personnummer: String,
    manadslon_kr: String,
    skatteavdrag_kr: String,
    lonekonto: String,
}

impl AnstalldFormular {
    fn till_inmatning(&self) -> Result<AnstalldInmatning, AnstalldFel> {
        let manadslon_kr: i64 = self
            .manadslon_kr
            .trim()
            .replace(' ', "")
            .parse()
            .map_err(|_| AnstalldFel::Validering("Månadslön måste anges i hela kronor".into()))?;
        let skatteavdrag_kr: i64 = self
            .skatteavdrag_kr
            .trim()
            .replace(' ', "")
            .parse()
            .map_err(|_| {
                AnstalldFel::Validering("Skatteavdrag måste anges i hela kronor".into())
            })?;
        let lonekonto: i32 = self
            .lonekonto
            .trim()
            .parse()
            .map_err(|_| AnstalldFel::Validering("Ogiltigt lönekonto".into()))?;
        Ok(AnstalldInmatning {
            namn: self.namn.clone(),
            personnummer: self.personnummer.clone(),
            manadslon_kr,
            skatteavdrag_kr,
            lonekonto,
        })
    }
}

async fn startsida(State(tillstand): State<AppTillstand>, headers: HeaderMap) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    rendera_startsida(&tillstand, &anrop, None, StatusCode::OK)
}

async fn form_skapa_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Form(formular): Form<AnstalldFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let inmatning = match formular.till_inmatning() {
        Ok(i) => i,
        Err(e) => {
            return rendera_startsida(
                &tillstand,
                &anrop,
                Some(&e.to_string()),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    match tillstand.db.skapa_anstalld(anrop.foretag_id, &inmatning) {
        Ok(_) => Redirect::to("/").into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            rendera_startsida(&tillstand, &anrop, Some(&e.to_string()), status)
        }
    }
}

async fn redigera_anstalld_sida(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let anstalld = match tillstand.db.hamta_anstalld(anrop.foretag_id, id) {
        Ok(Some(a)) => a,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Html(rendera_sida(
                    "Hittades inte",
                    "<section class=\"kort\"><p class=\"fel\">Den anställde hittades inte.</p></section>",
                    &anrop.kontext,
                )),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(rendera_sida(
                    "Fel",
                    &format!(
                        "<section class=\"kort\"><p class=\"fel\">{}</p></section>",
                        escapa_html(&e.to_string())
                    ),
                    &anrop.kontext,
                )),
            )
                .into_response();
        }
    };
    rendera_redigera_sida(&anrop, &anstalld, None, StatusCode::OK)
}

async fn form_uppdatera_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(formular): Form<AnstalldFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let nuvarande = match tillstand.db.hamta_anstalld(anrop.foretag_id, id) {
        Ok(Some(a)) => a,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let inmatning = match formular.till_inmatning() {
        Ok(i) => i,
        Err(e) => {
            return rendera_redigera_sida(
                &anrop,
                &nuvarande,
                Some(&e.to_string()),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    match tillstand
        .db
        .uppdatera_anstalld(anrop.foretag_id, id, &inmatning)
    {
        Ok(_) => Redirect::to("/").into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            rendera_redigera_sida(&anrop, &nuvarande, Some(&e.to_string()), status)
        }
    }
}

async fn form_avsluta_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.avsluta_anstalld(anrop.foretag_id, id) {
        Ok(_) => Redirect::to("/").into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::HittadesInte => StatusCode::NOT_FOUND,
                _ => StatusCode::BAD_REQUEST,
            };
            rendera_startsida(&tillstand, &anrop, Some(&e.to_string()), status)
        }
    }
}

async fn form_ta_bort_anstalld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.ta_bort_anstalld(anrop.foretag_id, id) {
        Ok(()) => Redirect::to("/").into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::HittadesInte => StatusCode::NOT_FOUND,
                AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            rendera_startsida(&tillstand, &anrop, Some(&e.to_string()), status)
        }
    }
}

fn rendera_startsida(
    tillstand: &AppTillstand,
    anrop: &BehorigtAnrop,
    felmeddelande: Option<&str>,
    status: StatusCode,
) -> Response {
    let bas = escapa_html(&anrop.kontext.bas_sokvag);
    let anstallda = match tillstand.db.lista_anstallda(anrop.foretag_id) {
        Ok(lista) => lista,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Html(rendera_sida(
                    "Fel",
                    &format!(
                        "<section class=\"kort\"><p class=\"fel\">{}</p></section>",
                        escapa_html(&e.to_string())
                    ),
                    &anrop.kontext,
                )),
            )
                .into_response();
        }
    };

    let fel_html = felmeddelande
        .map(|f| format!("<p class=\"fel\">{}</p>", escapa_html(f)))
        .unwrap_or_default();

    let tabell_html = if anstallda.is_empty() {
        "<p class=\"meta\">Inga anställda registrerade ännu.</p>".to_string()
    } else {
        let mut rader = String::new();
        for a in &anstallda {
            rader.push_str(&rendera_anstalld_rad(&bas, a));
        }
        format!(
            "<table>
               <thead>
                 <tr>
                   <th>Namn</th>
                   <th>Personnummer</th>
                   <th class=\"num\">Månadslön</th>
                   <th class=\"num\">Skatteavdrag</th>
                   <th>Konto</th>
                   <th>Status</th>
                   <th>Åtgärder</th>
                 </tr>
               </thead>
               <tbody>{rader}</tbody>
             </table>"
        )
    };

    let kropp = format!(
        r#"{fel_html}
        <section class="kort">
          <h2>Anställda</h2>
          {tabell_html}
        </section>
        <section class="kort">
          <h2>Lägg till anställd</h2>
          <form method="post" action="{bas}/anstallda" class="formular">
            <label>Namn
              <input type="text" name="namn" required maxlength="200">
            </label>
            <label>Personnummer eller samordningsnummer
              <input type="text" name="personnummer" required placeholder="ÅÅÅÅMMDD-NNNN">
            </label>
            <label>Månadslön (kr)
              <input type="number" name="manadslon_kr" required min="0" step="1">
            </label>
            <label>Skatteavdrag (kr)
              <input type="number" name="skatteavdrag_kr" required min="0" step="1">
            </label>
            <label>Lönekonto
              <select name="lonekonto">
                <option value="7210" selected>7210 – Löner till tjänstemän</option>
                <option value="7010">7010 – Löner till kollektivanställda</option>
                <option value="7220">7220 – Löner till företagsledare</option>
              </select>
            </label>
            <div>
              <button type="submit">Lägg till</button>
            </div>
          </form>
        </section>"#
    );

    (status, Html(rendera_sida("Lön", &kropp, &anrop.kontext))).into_response()
}

fn rendera_anstalld_rad(bas: &str, a: &Anstalld) -> String {
    let id = a.id;
    let namn = escapa_html(&a.namn);
    let pnr = escapa_html(a.personnummer.as_str());
    let lon = a.manadslon_kr();
    let skatt = a.skatteavdrag_kr();
    let konto = a.lonekonto;
    let status = if a.ar_aktiv() {
        "Aktiv"
    } else {
        "Avslutad"
    };

    let avsluta_knapp = if a.ar_aktiv() {
        format!(
            "<form method=\"post\" action=\"{bas}/anstallda/{id}/avsluta\" class=\"inline\"><button type=\"submit\">Avsluta</button></form>"
        )
    } else {
        String::new()
    };

    let ta_bort_knapp = if !a.har_bokford_lon {
        format!(
            "<form method=\"post\" action=\"{bas}/anstallda/{id}/ta-bort\" class=\"inline\"><button type=\"submit\" class=\"fara\">Ta bort</button></form>"
        )
    } else {
        String::new()
    };

    format!(
        "<tr>
           <td>{namn}</td>
           <td><code>{pnr}</code></td>
           <td class=\"num\">{lon} kr</td>
           <td class=\"num\">{skatt} kr</td>
           <td>{konto}</td>
           <td>{status}</td>
           <td class=\"atgarder\">
             <a href=\"{bas}/anstallda/{id}/redigera\">Ändra</a>
             {avsluta_knapp}
             {ta_bort_knapp}
           </td>
         </tr>"
    )
}

fn rendera_redigera_sida(
    anrop: &BehorigtAnrop,
    a: &Anstalld,
    felmeddelande: Option<&str>,
    status: StatusCode,
) -> Response {
    let bas = escapa_html(&anrop.kontext.bas_sokvag);
    let fel_html = felmeddelande
        .map(|f| format!("<p class=\"fel\">{}</p>", escapa_html(f)))
        .unwrap_or_default();
    let sel = |k: i32| if a.lonekonto == k { " selected" } else { "" };

    let kropp = format!(
        r#"{fel_html}
        <section class="kort">
          <h2>Ändra anställd</h2>
          <form method="post" action="{bas}/anstallda/{id}" class="formular">
            <label>Namn
              <input type="text" name="namn" required maxlength="200" value="{namn}">
            </label>
            <label>Personnummer eller samordningsnummer
              <input type="text" name="personnummer" required value="{pnr}">
            </label>
            <label>Månadslön (kr)
              <input type="number" name="manadslon_kr" required min="0" step="1" value="{lon}">
            </label>
            <label>Skatteavdrag (kr)
              <input type="number" name="skatteavdrag_kr" required min="0" step="1" value="{skatt}">
            </label>
            <label>Lönekonto
              <select name="lonekonto">
                <option value="7210"{s7210}>7210 – Löner till tjänstemän</option>
                <option value="7010"{s7010}>7010 – Löner till kollektivanställda</option>
                <option value="7220"{s7220}>7220 – Löner till företagsledare</option>
              </select>
            </label>
            <div class="atgarder">
              <button type="submit">Spara</button>
              <a href="{bas}/">Tillbaka</a>
            </div>
          </form>
        </section>"#,
        id = a.id,
        namn = escapa_html(&a.namn),
        pnr = escapa_html(a.personnummer.as_str()),
        lon = a.manadslon_kr(),
        skatt = a.skatteavdrag_kr(),
        s7210 = sel(7210),
        s7010 = sel(7010),
        s7220 = sel(7220),
    );

    (
        status,
        Html(rendera_sida("Ändra anställd", &kropp, &anrop.kontext)),
    )
        .into_response()
}

fn rendera_sida(rubrik: &str, innehall: &str, kontext: &AnropKontext) -> String {
    let version = env!("CARGO_PKG_VERSION");
    let anvandare_rad = kontext
        .anvandarnamn
        .as_deref()
        .map(|namn| format!("<p class=\"meta\">Inloggad som {}</p>", escapa_html(namn)))
        .unwrap_or_default();

    format!(
        r#"<!DOCTYPE html>
<html lang="sv">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Grundbok Lön – {rubrik}</title>
  <style>
    :root {{
      color-scheme: light dark;
      --bg: #ffffff;
      --fg: #1f2328;
      --muted: #59636e;
      --border: #d0d7de;
      --card: #f6f8fa;
      --danger: #cf222e;
    }}
    @media (prefers-color-scheme: dark) {{
      :root {{
        --bg: #0d1117;
        --fg: #e6edf3;
        --muted: #8b949e;
        --border: #30363d;
        --card: #161b22;
        --danger: #f85149;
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
    main {{ max-width: 60rem; margin: 0 auto; }}
    h1 {{ margin: 0 0 0.25rem 0; font-size: 1.5rem; }}
    h2 {{ margin: 0 0 0.75rem 0; font-size: 1.125rem; }}
    .kort {{
      margin-top: 1rem;
      padding: 1.25rem;
      background: var(--card);
      border: 1px solid var(--border);
      border-radius: 8px;
    }}
    .meta {{ color: var(--muted); font-size: 0.875rem; margin: 0.25rem 0 0 0; }}
    .fel {{ color: var(--danger); font-weight: 600; }}
    table {{ width: 100%; border-collapse: collapse; font-size: 0.925rem; }}
    th, td {{ text-align: left; padding: 0.5rem; border-bottom: 1px solid var(--border); }}
    .num {{ text-align: right; white-space: nowrap; }}
    .formular {{ display: grid; gap: 0.75rem; max-width: 28rem; }}
    .formular label {{ display: grid; gap: 0.25rem; font-size: 0.9rem; }}
    input, select, button {{
      font: inherit;
      padding: 0.4rem 0.6rem;
      border: 1px solid var(--border);
      border-radius: 6px;
      background: var(--bg);
      color: var(--fg);
    }}
    button {{ cursor: pointer; }}
    button.fara {{ color: var(--danger); }}
    form.inline {{ display: inline; }}
    .atgarder {{ display: flex; gap: 0.5rem; align-items: center; flex-wrap: wrap; }}
  </style>
</head>
<body>
  <main>
    <h1>{rubrik}</h1>
    <p class="meta">Grundbok Lön {version}</p>
    {anvandare_rad}
    {innehall}
  </main>
</body>
</html>
"#,
        rubrik = escapa_html(rubrik),
    )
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
    use axum::http::{Method, Request};
    use http_body_util::BodyExt;
    use std::path::PathBuf;
    use tower::ServiceExt;

    fn test_app() -> (Router, Db) {
        let konfig = StartKonfig {
            protokoll: 1,
            token: "gb_plg_test".into(),
            hemlighet: "delad-hemlighet".into(),
            grundbok_url: "http://127.0.0.1:8100".into(),
            data_dir: PathBuf::from("/tmp/test-lon"),
        };
        let db = Db::i_minnet().unwrap();
        (bygg_router(AppTillstand::ny(konfig, db.clone())), db)
    }

    fn req_med_kontext(
        metod: Method,
        uri: &str,
        foretag_id: i64,
        ratter: &str,
        kropp: Body,
    ) -> Request<Body> {
        Request::builder()
            .method(metod)
            .uri(uri)
            .header("X-Grundbok-Secret", "delad-hemlighet")
            .header("X-Grundbok-Company-Id", foretag_id.to_string())
            .header("X-Grundbok-User-Id", "1")
            .header("X-Grundbok-User-Name", "testanvandare")
            .header("X-Grundbok-User-Rights", ratter)
            .header("X-Grundbok-Base-Path", "/plugin/lon/biljett")
            .body(kropp)
            .unwrap()
    }

    #[tokio::test]
    async fn nekar_anrop_utan_eller_med_fel_hemlighet() {
        let (app, _) = test_app();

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
    async fn anvandare_med_bara_lasratt_nekas_anstallda_och_startsida() {
        let (app, _) = test_app();

        let html_svar = app
            .clone()
            .oneshot(req_med_kontext(Method::GET, "/", 1, "las", Body::empty()))
            .await
            .unwrap();
        assert_eq!(html_svar.status(), StatusCode::FORBIDDEN);

        let api_svar = app
            .clone()
            .oneshot(req_med_kontext(
                Method::GET,
                "/api/anstallda",
                1,
                "las",
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(api_svar.status(), StatusCode::FORBIDDEN);

        let post_svar = app
            .oneshot({
                let mut r = req_med_kontext(
                    Method::POST,
                    "/api/anstallda",
                    1,
                    "las,forslag",
                    Body::from(
                        r#"{"namn":"Anna","personnummer":"19850101-1236","manadslon_kr":40000,"skatteavdrag_kr":11000,"lonekonto":7210}"#,
                    ),
                );
                r.headers_mut()
                    .insert("content-type", "application/json".parse().unwrap());
                r
            })
            .await
            .unwrap();
        assert_eq!(post_svar.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn api_hanterar_personnummer_samordningsnummer_och_foretagsisolering() {
        let (app, db) = test_app();

        // Felaktigt personnummer -> 400
        let mut fel_req = req_med_kontext(
            Method::POST,
            "/api/anstallda",
            1,
            "las,skriv",
            Body::from(
                r#"{"namn":"Fel","personnummer":"19850101-1237","manadslon_kr":40000,"skatteavdrag_kr":11000,"lonekonto":7210}"#,
            ),
        );
        fel_req
            .headers_mut()
            .insert("content-type", "application/json".parse().unwrap());
        let fel_svar = app.clone().oneshot(fel_req).await.unwrap();
        assert_eq!(fel_svar.status(), StatusCode::BAD_REQUEST);

        // Giltigt samordningsnummer i företag 1 -> 201
        let mut ok_req = req_med_kontext(
            Method::POST,
            "/api/anstallda",
            1,
            "las,skriv",
            Body::from(
                r#"{"namn":"Sam Ordning","personnummer":"19900375-1238","manadslon_kr":38000,"skatteavdrag_kr":10500,"lonekonto":7010}"#,
            ),
        );
        ok_req
            .headers_mut()
            .insert("content-type", "application/json".parse().unwrap());
        let ok_svar = app.clone().oneshot(ok_req).await.unwrap();
        assert_eq!(ok_svar.status(), StatusCode::CREATED);
        let kropp = ok_svar.into_body().collect().await.unwrap().to_bytes();
        let skapad: Anstalld = serde_json::from_slice(&kropp).unwrap();
        assert_eq!(skapad.foretag_id, 1);
        assert_eq!(skapad.lonekonto, 7010);

        // Företag 2 ser inte företag 1:s anställd
        let f2_lista = app
            .clone()
            .oneshot(req_med_kontext(
                Method::GET,
                "/api/anstallda",
                2,
                "las,skriv",
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(f2_lista.status(), StatusCode::OK);
        let kropp = f2_lista.into_body().collect().await.unwrap().to_bytes();
        let lista: Vec<Anstalld> = serde_json::from_slice(&kropp).unwrap();
        assert!(lista.is_empty());

        let f2_hamta = app
            .clone()
            .oneshot(req_med_kontext(
                Method::GET,
                &format!("/api/anstallda/{}", skapad.id),
                2,
                "las,skriv",
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(f2_hamta.status(), StatusCode::NOT_FOUND);

        // Markera bokförd lön -> DELETE ger 409, POST /avsluta ger 200
        db.markera_bokford_lon(1, skapad.id).unwrap();
        let del_svar = app
            .clone()
            .oneshot(req_med_kontext(
                Method::DELETE,
                &format!("/api/anstallda/{}", skapad.id),
                1,
                "las,skriv",
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(del_svar.status(), StatusCode::CONFLICT);

        let avsluta_svar = app
            .oneshot(req_med_kontext(
                Method::POST,
                &format!("/api/anstallda/{}/avsluta", skapad.id),
                1,
                "las,skriv",
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(avsluta_svar.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn visar_startsida_och_halsa_med_ratt_hemlighet_och_skrivratt() {
        let (app, _) = test_app();

        let svar = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("X-Grundbok-Secret", "delad-hemlighet")
                    .header("X-Grundbok-Company-Id", "1")
                    .header("X-Grundbok-User-Rights", "las,skriv")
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
        assert_eq!(json["schema_version"], 2);
    }
}
