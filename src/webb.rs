//! HTTP-server för pluginet: hemlighetskontroll, behörighet, startsida och anställda.

use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{get, post, put};
use axum::{Form, Json, Router};
use serde::{Deserialize, Serialize};

use crate::agi_xml::{generera_agi_xml, AgiAvsandare};
use crate::anstalld::{Anstalld, AnstalldFel, AnstalldInmatning};
use crate::bokforing::{
    bygg_loneverifikation, bygg_skatteoverforing, idempotency_key_lon, idempotency_key_skatt,
    BokforingFel, GrundbokKlient, KONTO_BANK_STANDARD,
};
use crate::forman::FormanerRadInmatning;
use crate::lonekorning::{
    KorningStatus, LonekorningMedRader, NyLonekorning, UppdateraRadInmatning,
};
use crate::pdf::{alla_lonebesked_pdf, lonebesked_pdf};
use crate::protokoll::{hemlighet_stammer, AnropKontext};
use crate::semester::{RadSemesterInmatning, UppdateraSemesterInmatning};
use crate::sjuklon::SjukfranvaroInmatning;
use crate::skattetabell::{ImporteraTabellInmatning, KonfigureraSkattInmatning};
use crate::timlon::{KonfigureraTimlonInmatning, TimlonRadInmatning};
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
        .route("/korningar", get(korningar_sida).post(form_skapa_korning))
        .route("/korningar/{id}", get(visa_korning_sida))
        .route("/korningar/{id}/rader/{rad_id}", post(form_uppdatera_rad))
        .route("/korningar/{id}/granska", post(form_granska_korning))
        .route("/korningar/{id}/utkast", post(form_aterga_utkast))
        .route("/korningar/{id}/bokfor", post(form_bokfor_korning))
        .route("/korningar/{id}/skatt", post(form_overfor_skatt))
        .route("/korningar/{id}/synka", post(form_synka_korning))
        .route("/korningar/{id}/lonebesked/pdf", get(ladda_ner_alla_lonebesked))
        .route(
            "/korningar/{id}/lonebesked/{rad_id}/pdf",
            get(ladda_ner_ett_lonebesked),
        )
        .route("/korningar/{id}/ta-bort", post(form_ta_bort_korning))
        .route("/semester", get(semester_sida))
        .route("/agi", get(agi_sida))
        .route("/agi/{ar}/{manad}/xml", get(ladda_ner_agi_xml))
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
        .route("/api/anstallda/{id}/semester", put(api_uppdatera_semester))
        .route("/api/anstallda/{id}/timlon", put(api_konfigurera_timlon))
        .route("/api/anstallda/{id}/skatt", put(api_konfigurera_skatt))
        .route(
            "/api/korningar",
            get(api_lista_korningar).post(api_skapa_korning),
        )
        .route(
            "/api/korningar/{id}",
            get(api_hamta_korning).delete(api_ta_bort_korning),
        )
        .route("/api/korningar/{id}/rader/{rad_id}", put(api_uppdatera_rad))
        .route(
            "/api/korningar/{id}/rader/{rad_id}/semester",
            put(api_uppdatera_rad_semester),
        )
        .route(
            "/api/korningar/{id}/rader/{rad_id}/sjuklon",
            get(api_hamta_rad_sjuklon).put(api_uppdatera_rad_sjuklon),
        )
        .route(
            "/api/korningar/{id}/rader/{rad_id}/timmar",
            put(api_uppdatera_rad_timmar),
        )
        .route(
            "/api/korningar/{id}/rader/{rad_id}/formaner",
            get(api_hamta_rad_formaner).put(api_uppdatera_rad_formaner),
        )
        .route(
            "/api/korningar/{id}/rader/{rad_id}/berakna-skatt",
            post(api_berakna_rad_skatt),
        )
        .route("/api/korningar/{id}/granska", post(api_granska_korning))
        .route("/api/korningar/{id}/utkast", post(api_aterga_utkast))
        .route("/api/korningar/{id}/provkor", post(api_provkor_korning))
        .route("/api/korningar/{id}/bokfor", post(api_bokfor_korning))
        .route("/api/korningar/{id}/skatt", post(api_overfor_skatt))
        .route("/api/korningar/{id}/synka", post(api_synka_korning))
        .route("/api/agi/{ar}", get(api_agi_ar))
        .route("/api/agi/{ar}/{manad}", get(api_agi_manad))
        .route("/api/agi/{ar}/{manad}/xml", get(ladda_ner_agi_xml))
        .route("/api/semester/skuld", get(api_semester_skuld))
        .route("/api/skattetabell/importera", post(api_importera_skattetabell))
        .route("/api/skattetabell/ar", get(api_skattetabell_ar))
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

async fn api_lista_korningar(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.lista_lonekorningar(anrop.foretag_id) {
        Ok(lista) => (StatusCode::OK, Json(lista)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_skapa_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Json(inmatning): Json<NyLonekorning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.skapa_lonekorning(anrop.foretag_id, &inmatning) {
        Ok(k) => (StatusCode::CREATED, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_hamta_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => (StatusCode::OK, Json(k)).into_response(),
        Ok(None) => fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_rad(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Json(inmatning): Json<UppdateraRadInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .uppdatera_lonekorning_rad(anrop.foretag_id, id, rad_id, &inmatning)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_granska_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.markera_granskad(anrop.foretag_id, id) {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_aterga_utkast(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.aterga_till_utkast(anrop.foretag_id, id) {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_ta_bort_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.ta_bort_lonekorning(anrop.foretag_id, id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

#[derive(Deserialize, Default)]
struct BokforInmatning {
    #[serde(default)]
    bankkonto: Option<u16>,
}

#[derive(Deserialize)]
struct SkattInmatning {
    datum: String,
    #[serde(default)]
    dry_run: bool,
}

fn bokforing_fel_till_svar(fel: BokforingFel) -> Response {
    let status = match fel {
        BokforingFel::Regel(_) => StatusCode::BAD_REQUEST,
        BokforingFel::Behorighet(_) => StatusCode::FORBIDDEN,
        BokforingFel::Natverk(_) => StatusCode::BAD_GATEWAY,
    };
    (status, Json(serde_json::json!({ "fel": fel.to_string() }))).into_response()
}

async fn api_provkor_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Option<Json<BokforInmatning>>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(biljett) = anrop.kontext.biljett.as_deref() else {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "fel": "Användarbiljett saknas för anrop till Grundbok" })),
        )
            .into_response();
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        Ok(None) => return fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => return fel_till_api_svar(e),
    };
    let bankkonto = body
        .and_then(|b| b.0.bankkonto)
        .unwrap_or(KONTO_BANK_STANDARD);
    let utkast = match bygg_loneverifikation(&korning, bankkonto) {
        Ok(u) => u,
        Err(e) => return fel_till_api_svar(e),
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    match klient
        .provkor_verifikation(anrop.foretag_id, biljett, &utkast)
        .await
    {
        Ok(svar) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "utkast": utkast,
                "grundbok": svar,
            })),
        )
            .into_response(),
        Err(e) => bokforing_fel_till_svar(e),
    }
}

async fn api_bokfor_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    body: Option<Json<BokforInmatning>>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(biljett) = anrop.kontext.biljett.as_deref() else {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "fel": "Användarbiljett saknas för anrop till Grundbok" })),
        )
            .into_response();
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        Ok(None) => return fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => return fel_till_api_svar(e),
    };
    if korning.korning.status == KorningStatus::Bokford {
        return (StatusCode::OK, Json(korning)).into_response();
    }
    if korning.korning.status != KorningStatus::Granskad {
        return fel_till_api_svar(AnstalldFel::Konflikt(
            "Körningen måste granskas innan den kan bokföras".into(),
        ));
    }
    let bankkonto = body
        .and_then(|b| b.0.bankkonto)
        .unwrap_or(KONTO_BANK_STANDARD);
    let utkast = match bygg_loneverifikation(&korning, bankkonto) {
        Ok(u) => u,
        Err(e) => return fel_till_api_svar(e),
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    let nyckel = idempotency_key_lon(korning.korning.id);
    let ver = match klient
        .bokfor_verifikation(anrop.foretag_id, biljett, &nyckel, &utkast)
        .await
    {
        Ok(v) => v,
        Err(e) => return bokforing_fel_till_svar(e),
    };
    match tillstand
        .db
        .markera_bokford(anrop.foretag_id, id, Some(ver.id), Some(&ver.nummer))
    {
        Ok(uppdaterad) => (StatusCode::OK, Json(uppdaterad)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_overfor_skatt(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(inmatning): Json<SkattInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(biljett) = anrop.kontext.biljett.as_deref() else {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "fel": "Användarbiljett saknas för anrop till Grundbok" })),
        )
            .into_response();
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        Ok(None) => return fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => return fel_till_api_svar(e),
    };
    if korning.korning.status != KorningStatus::Bokford {
        return fel_till_api_svar(AnstalldFel::Konflikt(
            "Lönekörningen måste vara bokförd innan skatt och avgifter förs över till 1630".into(),
        ));
    }
    if !inmatning.dry_run && korning.korning.skatt_verifikation_id.is_some() {
        return fel_till_api_svar(AnstalldFel::Konflikt(
            "Skatt och arbetsgivaravgifter är redan överförda till 1630".into(),
        ));
    }
    let utkast = match bygg_skatteoverforing(&korning, &inmatning.datum) {
        Ok(u) => u,
        Err(e) => return fel_till_api_svar(e),
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    if inmatning.dry_run {
        return match klient
            .provkor_verifikation(anrop.foretag_id, biljett, &utkast)
            .await
        {
            Ok(svar) => (
                StatusCode::OK,
                Json(serde_json::json!({ "utkast": utkast, "grundbok": svar })),
            )
                .into_response(),
            Err(e) => bokforing_fel_till_svar(e),
        };
    }
    let nyckel = idempotency_key_skatt(korning.korning.id);
    let ver = match klient
        .bokfor_verifikation(anrop.foretag_id, biljett, &nyckel, &utkast)
        .await
    {
        Ok(v) => v,
        Err(e) => return bokforing_fel_till_svar(e),
    };
    match tillstand
        .db
        .markera_skatt_overford(anrop.foretag_id, id, ver.id)
    {
        Ok(uppdaterad) => (StatusCode::OK, Json(uppdaterad)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_synka_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        Ok(None) => return fel_till_api_svar(AnstalldFel::HittadesInte),
        Err(e) => return fel_till_api_svar(e),
    };
    let Some(ver_id) = korning.korning.verifikation_id else {
        return (StatusCode::OK, Json(korning)).into_response();
    };
    if korning.korning.rattad {
        return (StatusCode::OK, Json(korning)).into_response();
    }
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    match klient.ar_verifikation_rattad(anrop.foretag_id, ver_id).await {
        Ok(true) => match tillstand.db.markera_rattad(anrop.foretag_id, id) {
            Ok(uppdaterad) => (StatusCode::OK, Json(uppdaterad)).into_response(),
            Err(e) => fel_till_api_svar(e),
        },
        Ok(false) => (StatusCode::OK, Json(korning)).into_response(),
        Err(e) => bokforing_fel_till_svar(e),
    }
}

async fn api_agi_ar(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(ar): Path<i32>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.berakna_agi_ar(anrop.foretag_id, ar) {
        Ok(lista) => (StatusCode::OK, Json(lista)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_agi_manad(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((ar, manad)): Path<(i32, u32)>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.berakna_agi_manad(anrop.foretag_id, ar, manad) {
        Ok(agi) => (StatusCode::OK, Json(agi)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

#[derive(Deserialize, Default)]
struct AgiXmlQuery {
    #[serde(default)]
    orgnr: Option<String>,
    #[serde(default)]
    kontakt: Option<String>,
    #[serde(default)]
    telefon: Option<String>,
    #[serde(default)]
    epost: Option<String>,
}

async fn ladda_ner_agi_xml(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((ar, manad)): Path<(i32, u32)>,
    Query(q): Query<AgiXmlQuery>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let agi = match tillstand.db.berakna_agi_manad(anrop.foretag_id, ar, manad) {
        Ok(a) => a,
        Err(e) => return fel_till_api_svar(e),
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    let (foretag_namn, foretag_orgnr) = klient.hamta_foretag_info(anrop.foretag_id).await;
    let orgnr = q
        .orgnr
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(foretag_orgnr);
    let kontakt_namn = q
        .kontakt
        .filter(|s| !s.trim().is_empty())
        .or_else(|| anrop.kontext.anvandarnamn.clone())
        .unwrap_or(foretag_namn);

    let avsandare = AgiAvsandare {
        orgnr,
        kontakt_namn,
        kontakt_telefon: q.telefon.unwrap_or_default(),
        kontakt_epost: q.epost.unwrap_or_default(),
        skapad: format!("{:04}-{:02}-01T00:00:00", agi.ar, agi.manad),
    };
    let xml = match generera_agi_xml(&agi, &avsandare) {
        Ok(x) => x,
        Err(e) => return fel_till_api_svar(e),
    };
    let filnamn = format!("agi-{:04}-{:02}.xml", agi.ar, agi.manad);
    (
        StatusCode::OK,
        [
            (
                "content-type",
                "application/xml; charset=utf-8".to_string(),
            ),
            (
                "content-disposition",
                format!("attachment; filename=\"{filnamn}\""),
            ),
        ],
        xml,
    )
        .into_response()
}

async fn api_uppdatera_semester(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(inmatning): Json<UppdateraSemesterInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .uppdatera_semestersaldo(anrop.foretag_id, id, &inmatning)
    {
        Ok(a) => (StatusCode::OK, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_rad_semester(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Json(inmatning): Json<RadSemesterInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .uppdatera_rad_semester(anrop.foretag_id, id, rad_id, &inmatning)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_hamta_rad_sjuklon(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .hamta_sjukfranvaro_dagar(anrop.foretag_id, id, rad_id)
    {
        Ok(dagar) => (StatusCode::OK, Json(dagar)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_rad_sjuklon(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Json(inmatning): Json<SjukfranvaroInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .registrera_sjukfranvaro(anrop.foretag_id, id, rad_id, &inmatning)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_konfigurera_timlon(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(inmatning): Json<KonfigureraTimlonInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .konfigurera_timlon(anrop.foretag_id, id, &inmatning)
    {
        Ok(a) => (StatusCode::OK, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_rad_timmar(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Json(inmatning): Json<TimlonRadInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .registrera_arbetade_timmar(anrop.foretag_id, id, rad_id, &inmatning)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_hamta_rad_formaner(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.hamta_formaner(anrop.foretag_id, id, rad_id) {
        Ok(lista) => (StatusCode::OK, Json(lista)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_uppdatera_rad_formaner(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Json(inmatning): Json<FormanerRadInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .registrera_formaner(anrop.foretag_id, id, rad_id, &inmatning)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_konfigurera_skatt(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(inmatning): Json<KonfigureraSkattInmatning>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .konfigurera_skatt(anrop.foretag_id, id, &inmatning)
    {
        Ok(a) => (StatusCode::OK, Json(a)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_berakna_rad_skatt(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .berakna_skatt_pa_rad(anrop.foretag_id, id, rad_id)
    {
        Ok(k) => (StatusCode::OK, Json(k)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_importera_skattetabell(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Json(inmatning): Json<ImporteraTabellInmatning>,
) -> Response {
    let _anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand
        .db
        .importera_skattetabell(inmatning.ar, &inmatning.csv)
    {
        Ok(antal) => (
            StatusCode::OK,
            Json(serde_json::json!({ "ar": inmatning.ar, "importerade_rader": antal })),
        )
            .into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_skattetabell_ar(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
) -> Response {
    let _anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.importerade_skattetabell_ar() {
        Ok(ar) => (StatusCode::OK, Json(ar)).into_response(),
        Err(e) => fel_till_api_svar(e),
    }
}

async fn api_semester_skuld(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Query(q): Query<AgiQuery>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let ar = q.ar.unwrap_or(2026);
    let manad = q.manad.unwrap_or(12);
    match tillstand
        .db
        .berakna_semesterloneskuld(anrop.foretag_id, ar, manad)
    {
        Ok(s) => (StatusCode::OK, Json(s)).into_response(),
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
    let bas = escapa_html(&kontext.bas_sokvag);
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
    main {{ max-width: 68rem; margin: 0 auto; }}
    nav {{ display: flex; gap: 1rem; margin: 0.75rem 0 0 0; }}
    nav a {{ font-weight: 600; text-decoration: none; color: inherit; padding: 0.25rem 0.5rem; border: 1px solid var(--border); border-radius: 6px; }}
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
    tfoot td {{ font-weight: 600; }}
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
    input.kort-tal {{ width: 6.5rem; text-align: right; }}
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
    <nav>
      <a href="{bas}/">Anställda</a>
      <a href="{bas}/korningar">Lönekörningar</a>
      <a href="{bas}/semester">Semester</a>
      <a href="{bas}/agi">AGI</a>
    </nav>
    {innehall}
  </main>
</body>
</html>
"#,
        rubrik = escapa_html(rubrik),
    )
}

// ---------------------------------------------------------------------------
// HTML-gränssnitt för lönekörningar
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct NyKorningFormular {
    ar: String,
    manad: String,
    #[serde(default)]
    utbetalningsdag: String,
}

#[derive(Deserialize)]
struct RadFormular {
    brutto_kr: String,
    skatt_kr: String,
}

async fn korningar_sida(State(tillstand): State<AppTillstand>, headers: HeaderMap) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    rendera_korningar_sida(&tillstand, &anrop, None, StatusCode::OK)
}

async fn form_skapa_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Form(f): Form<NyKorningFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let ar: i32 = match f.ar.trim().parse() {
        Ok(v) => v,
        Err(_) => {
            return rendera_korningar_sida(
                &tillstand,
                &anrop,
                Some("Ogiltigt år"),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let manad: u32 = match f.manad.trim().parse() {
        Ok(v) => v,
        Err(_) => {
            return rendera_korningar_sida(
                &tillstand,
                &anrop,
                Some("Ogiltig månad"),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let utbetalningsdag = if f.utbetalningsdag.trim().is_empty() {
        None
    } else {
        Some(f.utbetalningsdag.trim().to_string())
    };
    match tillstand.db.skapa_lonekorning(
        anrop.foretag_id,
        &NyLonekorning {
            ar,
            manad,
            utbetalningsdag,
        },
    ) {
        Ok(k) => Redirect::to(&format!("/korningar/{}", k.korning.id)).into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            rendera_korningar_sida(&tillstand, &anrop, Some(&e.to_string()), status)
        }
    }
}

async fn visa_korning_sida(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    rendera_korning_detalj(&anrop, &korning, None, StatusCode::OK)
}

async fn form_uppdatera_rad(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
    Form(f): Form<RadFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let brutto_kr: i64 = match f.brutto_kr.trim().replace(' ', "").parse() {
        Ok(v) => v,
        Err(_) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                "Bruttolön måste anges i hela kronor",
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let skatt_kr: i64 = match f.skatt_kr.trim().replace(' ', "").parse() {
        Ok(v) => v,
        Err(_) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                "Skatteavdrag måste anges i hela kronor",
                StatusCode::BAD_REQUEST,
            );
        }
    };
    match tillstand.db.uppdatera_lonekorning_rad(
        anrop.foretag_id,
        id,
        rad_id,
        &UppdateraRadInmatning {
            brutto_kr,
            skatt_kr,
        },
    ) {
        Ok(_) => Redirect::to(&format!("/korningar/{id}")).into_response(),
        Err(e) => {
            let status = match e {
                AnstalldFel::Konflikt(_) => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), status)
        }
    }
}

async fn form_granska_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.markera_granskad(anrop.foretag_id, id) {
        Ok(_) => Redirect::to(&format!("/korningar/{id}")).into_response(),
        Err(e) => visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::CONFLICT),
    }
}

async fn form_aterga_utkast(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.aterga_till_utkast(anrop.foretag_id, id) {
        Ok(_) => Redirect::to(&format!("/korningar/{id}")).into_response(),
        Err(e) => visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::CONFLICT),
    }
}

async fn form_ta_bort_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    match tillstand.db.ta_bort_lonekorning(anrop.foretag_id, id) {
        Ok(()) => Redirect::to("/korningar").into_response(),
        Err(e) => visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::CONFLICT),
    }
}

#[derive(Deserialize, Default)]
struct BokforFormular {
    #[serde(default)]
    bankkonto: String,
}

#[derive(Deserialize)]
struct SkattFormular {
    datum: String,
}

async fn form_bokfor_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(f): Form<BokforFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(biljett) = anrop.kontext.biljett.as_deref() else {
        return visa_korning_med_fel(
            &tillstand,
            &anrop,
            id,
            "Användarbiljett saknas för anrop till Grundbok",
            StatusCode::FORBIDDEN,
        );
    };
    let bankkonto = if f.bankkonto.trim().is_empty() {
        KONTO_BANK_STANDARD
    } else {
        match f.bankkonto.trim().parse::<u16>() {
            Ok(k) => k,
            Err(_) => {
                return visa_korning_med_fel(
                    &tillstand,
                    &anrop,
                    id,
                    "Ogiltigt bankkonto",
                    StatusCode::BAD_REQUEST,
                );
            }
        }
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let utkast = match bygg_loneverifikation(&korning, bankkonto) {
        Ok(u) => u,
        Err(e) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                &e.to_string(),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    // Provkör först så att Grundbok validerar konton och period innan bokföring.
    if let Err(e) = klient
        .provkor_verifikation(anrop.foretag_id, biljett, &utkast)
        .await
    {
        return visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::BAD_REQUEST);
    }
    let nyckel = idempotency_key_lon(korning.korning.id);
    let ver = match klient
        .bokfor_verifikation(anrop.foretag_id, biljett, &nyckel, &utkast)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                &e.to_string(),
                StatusCode::BAD_GATEWAY,
            );
        }
    };
    match tillstand
        .db
        .markera_bokford(anrop.foretag_id, id, Some(ver.id), Some(&ver.nummer))
    {
        Ok(_) => Redirect::to(&format!("/korningar/{id}")).into_response(),
        Err(e) => visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::CONFLICT),
    }
}

async fn form_overfor_skatt(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(f): Form<SkattFormular>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let Some(biljett) = anrop.kontext.biljett.as_deref() else {
        return visa_korning_med_fel(
            &tillstand,
            &anrop,
            id,
            "Användarbiljett saknas för anrop till Grundbok",
            StatusCode::FORBIDDEN,
        );
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let utkast = match bygg_skatteoverforing(&korning, &f.datum) {
        Ok(u) => u,
        Err(e) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                &e.to_string(),
                StatusCode::BAD_REQUEST,
            );
        }
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    let nyckel = idempotency_key_skatt(korning.korning.id);
    let ver = match klient
        .bokfor_verifikation(anrop.foretag_id, biljett, &nyckel, &utkast)
        .await
    {
        Ok(v) => v,
        Err(e) => {
            return visa_korning_med_fel(
                &tillstand,
                &anrop,
                id,
                &e.to_string(),
                StatusCode::BAD_GATEWAY,
            );
        }
    };
    match tillstand
        .db
        .markera_skatt_overford(anrop.foretag_id, id, ver.id)
    {
        Ok(_) => Redirect::to(&format!("/korningar/{id}")).into_response(),
        Err(e) => visa_korning_med_fel(&tillstand, &anrop, id, &e.to_string(), StatusCode::CONFLICT),
    }
}

async fn form_synka_korning(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let korning = match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => k,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if let Some(ver_id) = korning.korning.verifikation_id {
        let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
        match klient.ar_verifikation_rattad(anrop.foretag_id, ver_id).await {
            Ok(true) => {
                let _ = tillstand.db.markera_rattad(anrop.foretag_id, id);
            }
            Ok(false) => {}
            Err(e) => {
                return visa_korning_med_fel(
                    &tillstand,
                    &anrop,
                    id,
                    &e.to_string(),
                    StatusCode::BAD_GATEWAY,
                );
            }
        }
    }
    Redirect::to(&format!("/korningar/{id}")).into_response()
}

async fn ladda_ner_alla_lonebesked(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    let (arbetsgivare, orgnr) = klient.hamta_foretag_info(anrop.foretag_id).await;
    let besked = match tillstand
        .db
        .bygg_lonebesked(anrop.foretag_id, id, &arbetsgivare, &orgnr)
    {
        Ok(b) => b,
        Err(e) => return fel_till_api_svar(e),
    };
    let poster: Vec<_> = besked.into_iter().map(|(_, d)| d).collect();
    let filnamn = poster
        .first()
        .map(|p| format!("lonebesked-{:04}-{:02}.pdf", p.ar, p.manad))
        .unwrap_or_else(|| format!("lonebesked-{id}.pdf"));
    let pdf = alla_lonebesked_pdf(&poster);
    pdf_svar(&filnamn, pdf)
}

async fn ladda_ner_ett_lonebesked(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Path((id, rad_id)): Path<(i64, i64)>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, false) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let klient = GrundbokKlient::ny(&tillstand.konfig.grundbok_url, &tillstand.konfig.token);
    let (arbetsgivare, orgnr) = klient.hamta_foretag_info(anrop.foretag_id).await;
    let besked = match tillstand
        .db
        .bygg_lonebesked(anrop.foretag_id, id, &arbetsgivare, &orgnr)
    {
        Ok(b) => b,
        Err(e) => return fel_till_api_svar(e),
    };
    let Some((_, data)) = besked.into_iter().find(|(rid, _)| *rid == rad_id) else {
        return fel_till_api_svar(AnstalldFel::HittadesInte);
    };
    let filnamn = format!("lonebesked-{:04}-{:02}-rad-{rad_id}.pdf", data.ar, data.manad);
    let pdf = lonebesked_pdf(&data);
    pdf_svar(&filnamn, pdf)
}

fn pdf_svar(filnamn: &str, bytes: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [
            ("content-type", "application/pdf".to_string()),
            (
                "content-disposition",
                format!("attachment; filename=\"{filnamn}\""),
            ),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Deserialize, Default)]
struct AgiQuery {
    ar: Option<i32>,
    manad: Option<u32>,
}

async fn semester_sida(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Query(q): Query<AgiQuery>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let ar = q.ar.unwrap_or(2026);
    let manad = q.manad.unwrap_or(12);
    let skuld = match tillstand
        .db
        .berakna_semesterloneskuld(anrop.foretag_id, ar, manad)
    {
        Ok(s) => s,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Html(rendera_sida(
                    "Semester",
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

    let mut rader_html = String::new();
    for r in &skuld.rader {
        rader_html.push_str(&format!(
            "<tr>
               <td>{}</td>
               <td class=\"num\">{}</td>
               <td class=\"num\">{}</td>
               <td class=\"num\">{}</td>
               <td class=\"num\">{}</td>
               <td class=\"num\">{} kr</td>
               <td class=\"num\">{} kr</td>
             </tr>",
            escapa_html(&r.anstalld_namn),
            r.intjanade_dagar,
            r.sparade_dagar,
            r.uttagna_dagar,
            r.kvarvarande_dagar,
            r.skuld_lon_ore / 100,
            r.skuld_sociala_ore / 100,
        ));
    }
    let kropp = format!(
        r#"<section class="kort">
          <h2>Semesterlöneskuld ({ar:04}-{manad:02})</h2>
          <p class="meta">Beräknad enligt sammalöneregeln i Semesterlagen (4,6 % + 0,43 % = 5,03 % av månadslönen per kvarvarande dag). Konto 2920 (semesterlöneskuld) och 2941 (sociala avgifter).</p>
          <table>
            <thead>
              <tr>
                <th>Anställd</th>
                <th class="num">Intjänade</th>
                <th class="num">Sparade</th>
                <th class="num">Uttagna</th>
                <th class="num">Kvar</th>
                <th class="num">Skuld (2920)</th>
                <th class="num">Sociala avg. (2941)</th>
              </tr>
            </thead>
            <tbody>{rader_html}</tbody>
            <tfoot>
              <tr>
                <td colspan="5">Summa</td>
                <td class="num">{} kr</td>
                <td class="num">{} kr</td>
              </tr>
            </tfoot>
          </table>
        </section>"#,
        skuld.summa_skuld_lon_ore / 100,
        skuld.summa_skuld_sociala_ore / 100,
    );
    (
        StatusCode::OK,
        Html(rendera_sida("Semester", &kropp, &anrop.kontext)),
    )
        .into_response()
}

async fn agi_sida(
    State(tillstand): State<AppTillstand>,
    headers: HeaderMap,
    Query(q): Query<AgiQuery>,
) -> Response {
    let anrop = match kontrollera_skriv_och_foretag(&headers, true) {
        Ok(a) => a,
        Err(r) => return r,
    };
    let bas = escapa_html(&anrop.kontext.bas_sokvag);
    let ar = q.ar.unwrap_or(2026);
    let manader = match tillstand.db.berakna_agi_ar(anrop.foretag_id, ar) {
        Ok(m) => m,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Html(rendera_sida(
                    "AGI",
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

    let mut oversikt_rader = String::new();
    for m in &manader {
        let diff_text = if m.avrundningsdiff_avgift_kr != 0 {
            format!("{:+} kr", m.avrundningsdiff_avgift_kr)
        } else {
            "0 kr".to_string()
        };
        let status = if m.har_loner {
            "Bokförd"
        } else {
            "Inga löner (noll-AGI)"
        };
        oversikt_rader.push_str(&format!(
            "<tr>
               <td><a href=\"{bas}/agi?ar={ar}&amp;manad={manad}\">{ar:04}-{manad:02}</a></td>
               <td>{sista}</td>
               <td>{status}</td>
               <td class=\"num\">{r487} kr</td>
               <td class=\"num\">{r497} kr</td>
               <td class=\"num\">{summa} kr</td>
               <td class=\"num\">{diff_text}</td>
             </tr>",
            manad = m.manad,
            sista = escapa_html(&m.sista_dag),
            r487 = m.ruta_487_kr,
            r497 = m.ruta_497_kr,
            summa = m.summa_att_betala_kr,
        ));
    }

    let detalj_html = if let Some(vald_manad) = q.manad.filter(|m| (1..=12).contains(m)) {
        let m = &manader[(vald_manad - 1) as usize];
        let diff_varning = if m.avrundningsdiff_avgift_kr != 0 {
            format!(
                "<p class=\"fel\">Avrundningsskillnad mot bokförd arbetsgivaravgift ({} kr): {:+} kr (enligt Skatteverkets avrundning per avgiftsgrupp).</p>",
                m.bokford_avgift_kr, m.avrundningsdiff_avgift_kr
            )
        } else {
            String::new()
        };
        let individ_html = if m.individuppgifter.is_empty() {
            "<p class=\"meta\">Inga bokförda löner för denna månad (lämna noll-AGI om företaget är registrerat som arbetsgivare).</p>".to_string()
        } else {
            let mut rader = String::new();
            for ind in &m.individuppgifter {
                rader.push_str(&format!(
                    "<tr>
                       <td>{namn}</td>
                       <td><code>{pnr}</code></td>
                       <td class=\"num\">{r011} kr</td>
                       <td class=\"num\">{r001} kr</td>
                       <td>{avgift}</td>
                     </tr>",
                    namn = escapa_html(&ind.anstalld_namn),
                    pnr = escapa_html(ind.personnummer.as_str()),
                    r011 = ind.ruta_011_kr,
                    r001 = ind.ruta_001_kr,
                    avgift = escapa_html(&ind.avgift_text),
                ));
            }
            format!(
                "<table>
                   <thead>
                     <tr>
                       <th>Anställd</th>
                       <th>Personnummer</th>
                       <th class=\"num\">Bruttolön (ruta 011)</th>
                       <th class=\"num\">Skatteavdrag (ruta 001)</th>
                       <th>Avgiftsgrupp</th>
                     </tr>
                   </thead>
                   <tbody>{rader}</tbody>
                 </table>"
            )
        };
        format!(
            "<section class=\"kort\">
               <h2>Individuppgifter {ar:04}-{vald_manad:02} (sista dag {sista})</h2>
               <p class=\"meta\">Huvuduppgift: ruta 487 = {r487} kr, ruta 497 = {r497} kr, att betala = {summa} kr. <a href=\"{bas}/agi/{ar}/{vald_manad}/xml\">Ladda ner AGI-fil (XML)</a></p>
               {diff_varning}
               {individ_html}
             </section>",
            sista = escapa_html(&m.sista_dag),
            r487 = m.ruta_487_kr,
            r497 = m.ruta_497_kr,
            summa = m.summa_att_betala_kr,
        )
    } else {
        String::new()
    };

    let kropp = format!(
        r#"<section class="kort">
          <h2>Arbetsgivardeklaration (AGI) – {ar}</h2>
          <p class="meta">Fyll i uppgifterna manuellt hos Skatteverket – pluginet lämnar inte in något.</p>
          <table>
            <thead>
              <tr>
                <th>Period</th>
                <th>Sista dag</th>
                <th>Status</th>
                <th class="num">Arbetsgivaravgifter (487)</th>
                <th class="num">Skatteavdrag (497)</th>
                <th class="num">Att betala</th>
                <th class="num">Avrundningsdiff</th>
              </tr>
            </thead>
            <tbody>{oversikt_rader}</tbody>
          </table>
        </section>
        {detalj_html}"#
    );

    (
        StatusCode::OK,
        Html(rendera_sida(
            "Arbetsgivardeklaration (AGI)",
            &kropp,
            &anrop.kontext,
        )),
    )
        .into_response()
}

fn visa_korning_med_fel(
    tillstand: &AppTillstand,
    anrop: &BehorigtAnrop,
    id: i64,
    fel: &str,
    status: StatusCode,
) -> Response {
    match tillstand.db.hamta_lonekorning(anrop.foretag_id, id) {
        Ok(Some(k)) => rendera_korning_detalj(anrop, &k, Some(fel), status),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn rendera_korningar_sida(
    tillstand: &AppTillstand,
    anrop: &BehorigtAnrop,
    felmeddelande: Option<&str>,
    status: StatusCode,
) -> Response {
    let bas = escapa_html(&anrop.kontext.bas_sokvag);
    let korningar = match tillstand.db.lista_lonekorningar(anrop.foretag_id) {
        Ok(lista) => lista,
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let fel_html = felmeddelande
        .map(|f| format!("<p class=\"fel\">{}</p>", escapa_html(f)))
        .unwrap_or_default();

    let lista_html = if korningar.is_empty() {
        "<p class=\"meta\">Inga lönekörningar skapade ännu.</p>".to_string()
    } else {
        let mut rader = String::new();
        for k in &korningar {
            let period = format!("{:04}-{:02}", k.korning.ar, k.korning.manad);
            let status_text = if k.korning.rattad {
                "Rättad"
            } else {
                k.korning.status.etikett()
            };
            rader.push_str(&format!(
                "<tr>
                   <td><a href=\"{bas}/korningar/{id}\">{period}</a></td>
                   <td>{utb}</td>
                   <td>{status_text}</td>
                   <td class=\"num\">{antal}</td>
                   <td class=\"num\">{brutto} kr</td>
                   <td class=\"num\">{avgift} kr</td>
                   <td class=\"num\">{netto} kr</td>
                 </tr>",
                id = k.korning.id,
                utb = escapa_html(&k.korning.utbetalningsdag),
                antal = k.rader.len(),
                brutto = k.summa_brutto_ore / 100,
                avgift = k.summa_arbetsgivaravgift_ore / 100,
                netto = k.summa_netto_ore / 100,
            ));
        }
        format!(
            "<table>
               <thead>
                 <tr>
                   <th>Period</th>
                   <th>Utbetalningsdag</th>
                   <th>Status</th>
                   <th class=\"num\">Anställda</th>
                   <th class=\"num\">Bruttolön</th>
                   <th class=\"num\">Arbetsgivaravgift</th>
                   <th class=\"num\">Nettolön</th>
                 </tr>
               </thead>
               <tbody>{rader}</tbody>
             </table>"
        )
    };

    let kropp = format!(
        r#"{fel_html}
        <section class="kort">
          <h2>Lönekörningar</h2>
          {lista_html}
        </section>
        <section class="kort">
          <h2>Ny månatlig lönekörning</h2>
          <form method="post" action="{bas}/korningar" class="formular">
            <label>År
              <input type="number" name="ar" required min="2026" max="2100" value="2026">
            </label>
            <label>Månad (1–12)
              <input type="number" name="manad" required min="1" max="12" value="1">
            </label>
            <label>Utbetalningsdag (valfri, annars den 25:e)
              <input type="date" name="utbetalningsdag">
            </label>
            <div>
              <button type="submit">Skapa utkast</button>
            </div>
          </form>
        </section>"#
    );

    (
        status,
        Html(rendera_sida("Lönekörningar", &kropp, &anrop.kontext)),
    )
        .into_response()
}

fn rendera_korning_detalj(
    anrop: &BehorigtAnrop,
    k: &LonekorningMedRader,
    felmeddelande: Option<&str>,
    status: StatusCode,
) -> Response {
    let bas = escapa_html(&anrop.kontext.bas_sokvag);
    let fel_html = felmeddelande
        .map(|f| format!("<p class=\"fel\">{}</p>", escapa_html(f)))
        .unwrap_or_default();
    let period = format!("{:04}-{:02}", k.korning.ar, k.korning.manad);
    let ar_utkast = k.korning.status == KorningStatus::Utkast;

    let mut rader_html = String::new();
    for r in &k.rader {
        let namn = escapa_html(&r.anstalld_namn);
        let avgift_text = escapa_html(&r.avgift_text);
        if ar_utkast {
            rader_html.push_str(&format!(
                "<tr>
                   <td>{namn}</td>
                   <td>{konto}</td>
                   <td class=\"num\" colspan=\"2\">
                     <form method=\"post\" action=\"{bas}/korningar/{kid}/rader/{rid}\" class=\"atgarder\">
                       <input class=\"kort-tal\" type=\"number\" name=\"brutto_kr\" value=\"{brutto}\" min=\"0\" step=\"1\" aria-label=\"Bruttolön\">
                       <input class=\"kort-tal\" type=\"number\" name=\"skatt_kr\" value=\"{skatt}\" min=\"0\" step=\"1\" aria-label=\"Skatteavdrag\">
                       <button type=\"submit\">Spara</button>
                     </form>
                   </td>
                   <td class=\"num\">{avgift} kr<div class=\"meta\">{avgift_text}</div></td>
                   <td class=\"num\">{netto} kr</td>
                 </tr>",
                konto = r.lonekonto,
                kid = k.korning.id,
                rid = r.id,
                brutto = r.brutto_ore / 100,
                skatt = r.skatt_ore / 100,
                avgift = r.arbetsgivaravgift_ore / 100,
                netto = r.netto_ore / 100,
            ));
        } else {
            let pdf_lank = if k.korning.status == KorningStatus::Bokford {
                format!(
                    " <a href=\"{bas}/korningar/{kid}/lonebesked/{rid}/pdf\">Lönebesked PDF</a>",
                    kid = k.korning.id,
                    rid = r.id
                )
            } else {
                String::new()
            };
            rader_html.push_str(&format!(
                "<tr>
                   <td>{namn}{pdf_lank}</td>
                   <td>{konto}</td>
                   <td class=\"num\">{brutto} kr</td>
                   <td class=\"num\">{skatt} kr</td>
                   <td class=\"num\">{avgift} kr<div class=\"meta\">{avgift_text}</div></td>
                   <td class=\"num\">{netto} kr</td>
                 </tr>",
                konto = r.lonekonto,
                brutto = r.brutto_ore / 100,
                skatt = r.skatt_ore / 100,
                avgift = r.arbetsgivaravgift_ore / 100,
                netto = r.netto_ore / 100,
            ));
        }
    }

    let varning_en = if k.rader.len() == 1 && k.korning.status != KorningStatus::Bokford {
        "<p class=\"fel\">Obs: Körningen innehåller bara en anställd. Inga namn skrivs i verifikationen, men lönen går ändå att läsa ut ur bokföringen.</p>"
    } else {
        ""
    };

    let knappar = match k.korning.status {
        KorningStatus::Utkast => format!(
            "<div class=\"atgarder\">
               <form method=\"post\" action=\"{bas}/korningar/{id}/granska\" class=\"inline\"><button type=\"submit\">Markera som granskad</button></form>
               <form method=\"post\" action=\"{bas}/korningar/{id}/ta-bort\" class=\"inline\"><button type=\"submit\" class=\"fara\">Ta bort utkast</button></form>
             </div>",
            id = k.korning.id,
        ),
        KorningStatus::Granskad => format!(
            "<div class=\"atgarder\">
               <form method=\"post\" action=\"{bas}/korningar/{id}/bokfor\" class=\"atgarder\">
                 <label>Bankkonto <input class=\"kort-tal\" type=\"number\" name=\"bankkonto\" value=\"1930\"></label>
                 <button type=\"submit\">Bokför i Grundbok</button>
               </form>
               <form method=\"post\" action=\"{bas}/korningar/{id}/utkast\" class=\"inline\"><button type=\"submit\">Tillbaka till utkast</button></form>
             </div>",
            id = k.korning.id,
        ),
        KorningStatus::Bokford => {
            let ver_info = k
                .korning
                .verifikation_nummer
                .as_deref()
                .map(|nr| format!("Verifikation: {}", escapa_html(nr)))
                .unwrap_or_else(|| "Körningen är bokförd och låst.".into());
            let rattad_info = if k.korning.rattad {
                "<p class=\"fel\">Verifikationen är rättad i Grundbok. Du kan nu skapa en ny lönekörning för månaden.</p>".to_string()
            } else {
                format!(
                    "<form method=\"post\" action=\"{bas}/korningar/{id}/synka\" class=\"inline\"><button type=\"submit\">Kontrollera status i Grundbok</button></form>",
                    id = k.korning.id
                )
            };
            let skatt_del = if k.korning.rattad {
                String::new()
            } else if k.korning.skatt_verifikation_id.is_some() {
                "<p class=\"meta\">Skatt (2710) och arbetsgivaravgifter (2731) är överförda till skattekontot 1630.</p>".to_string()
            } else {
                format!(
                    "<form method=\"post\" action=\"{bas}/korningar/{id}/skatt\" class=\"atgarder\" style=\"margin-top:0.5rem;\">
                       <label>Datum för överföring till 1630 <input type=\"date\" name=\"datum\" required value=\"{utb}\"></label>
                       <button type=\"submit\">För över skatt och avgifter till 1630</button>
                     </form>",
                    id = k.korning.id,
                    utb = escapa_html(&k.korning.utbetalningsdag),
                )
            };
            let alla_pdf = format!(
                "<a href=\"{bas}/korningar/{id}/lonebesked/pdf\">Ladda ner alla lönebesked (PDF)</a>",
                id = k.korning.id
            );
            format!("<p class=\"meta\">{ver_info}</p><div class=\"atgarder\">{alla_pdf} {rattad_info}</div>{skatt_del}")
        }
    };

    let kropp = format!(
        r#"{fel_html}{varning_en}
        <section class="kort">
          <h2>Lönekörning {period} ({status_etikett})</h2>
          <p class="meta">Utbetalningsdag: {utb}</p>
          <table>
            <thead>
              <tr>
                <th>Anställd</th>
                <th>Konto</th>
                <th class="num">Bruttolön</th>
                <th class="num">Skatteavdrag</th>
                <th class="num">Arbetsgivaravgift</th>
                <th class="num">Nettolön</th>
              </tr>
            </thead>
            <tbody>{rader_html}</tbody>
            <tfoot>
              <tr>
                <td colspan="2">Summa</td>
                <td class="num">{s_brutto} kr</td>
                <td class="num">{s_skatt} kr</td>
                <td class="num">{s_avgift} kr</td>
                <td class="num">{s_netto} kr</td>
              </tr>
            </tfoot>
          </table>
          <div style="margin-top: 1rem;">{knappar}</div>
        </section>"#,
        status_etikett = k.korning.status.etikett(),
        utb = escapa_html(&k.korning.utbetalningsdag),
        s_brutto = k.summa_brutto_ore / 100,
        s_skatt = k.summa_skatt_ore / 100,
        s_avgift = k.summa_arbetsgivaravgift_ore / 100,
        s_netto = k.summa_netto_ore / 100,
    );

    (
        status,
        Html(rendera_sida(
            &format!("Lönekörning {period}"),
            &kropp,
            &anrop.kontext,
        )),
    )
        .into_response()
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
        assert_eq!(json["schema_version"], 8);
    }
}
