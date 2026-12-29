//! Processnivå-test: starta binären exakt som Grundbok gör (stdin -> port på stdout -> HTTP -> EOF).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tempfile::tempdir;

fn las_http_svar(port: u16, sokvag: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("kunde inte ansluta");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    let mut req = format!("GET {sokvag} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).unwrap();

    let mut svar = String::new();
    stream.read_to_string(&mut svar).unwrap();
    let status = svar
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .expect("kunde inte läsa HTTP-status");
    (status, svar)
}

#[test]
fn startar_svarar_med_port_skapar_db_och_avslutas_vid_stdin_eof() {
    let dir = tempdir().unwrap();
    let data_dir = dir.path().join("data");
    let hemlighet = "superhemlig-nyckel-123";

    let mut barn = Command::new(env!("CARGO_BIN_EXE_grundbok-lon"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("kunde inte starta grundbok-lon");

    let mut stdin = barn.stdin.take().unwrap();
    let stdout = barn.stdout.take().unwrap();

    let start_json = serde_json::json!({
        "protokoll": 1,
        "token": "gb_plg_testtoken",
        "hemlighet": hemlighet,
        "grundbok_url": "http://127.0.0.1:8100",
        "data_dir": data_dir,
    });
    writeln!(stdin, "{start_json}").unwrap();
    stdin.flush().unwrap();

    let mut stdout_lasare = BufReader::new(stdout);
    let mut port_rad = String::new();
    stdout_lasare.read_line(&mut port_rad).unwrap();
    let port_json: serde_json::Value =
        serde_json::from_str(port_rad.trim()).expect("första raden på stdout ska vara giltig JSON");
    let port = port_json["port"].as_u64().expect("port saknas") as u16;
    assert!(port > 0);

    // SQLite-databasen ska ha skapats i pluginets datakatalog.
    assert!(data_dir.join("grundbok_lon.db").exists());

    // Utan hemlighet -> 401
    let (status_utan, _) = las_http_svar(port, "/", &[]);
    assert_eq!(status_utan, 401);

    // Fel hemlighet -> 401
    let (status_fel, _) = las_http_svar(port, "/", &[("X-Grundbok-Secret", "fel")]);
    assert_eq!(status_fel, 401);

    // Bara läsrätt -> 403
    let (status_las, _) = las_http_svar(
        port,
        "/",
        &[
            ("X-Grundbok-Secret", hemlighet),
            ("X-Grundbok-Company-Id", "1"),
            ("X-Grundbok-User-Rights", "las"),
        ],
    );
    assert_eq!(status_las, 403);

    // Rätt hemlighet och skrivrätt -> 200 och startsida
    let (status_ok, svar_ok) = las_http_svar(
        port,
        "/",
        &[
            ("X-Grundbok-Secret", hemlighet),
            ("X-Grundbok-Company-Id", "1"),
            ("X-Grundbok-User-Rights", "las,skriv"),
        ],
    );
    assert_eq!(status_ok, 200);
    assert!(svar_ok.contains("<h1>Lön</h1>"));

    // Rätt hemlighet på /health -> 200 och schema_version 4
    let (status_halsa, svar_halsa) =
        las_http_svar(port, "/health", &[("X-Grundbok-Secret", hemlighet)]);
    assert_eq!(status_halsa, 200);
    assert!(svar_halsa.contains("\"schema_version\":4"));

    // Stäng stdin -> processen ska avslutas snyggt.
    drop(stdin);
    let start = Instant::now();
    let exit = loop {
        if let Some(status) = barn.try_wait().unwrap() {
            break status;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "grundbok-lon avslutades inte när stdin stängdes"
        );
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(exit.success(), "grundbok-lon avslutades med felkod: {exit}");
}

#[test]
fn manifest_matchar_protokoll_och_crate_version() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/grundbok-plugin.json"
    ))
    .expect("grundbok-plugin.json ska finnas i projektroten");
    let m: serde_json::Value = serde_json::from_str(&text).expect("ogiltig JSON i manifestet");

    assert_eq!(m["namn"], "lon");
    assert_eq!(m["titel"], "Lön");
    assert_eq!(m["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(m["protokoll"], 1);
    assert_eq!(m["ratter"], serde_json::json!(["las", "skriv"]));
    assert_eq!(m["former"], serde_json::json!(["ab"]));
    assert_eq!(
        m["system"]["linux-x86_64"]["startprogram"],
        "grundbok-lon"
    );
    assert_eq!(
        m["system"]["windows-x86_64"]["startprogram"],
        "grundbok-lon.exe"
    );
}

