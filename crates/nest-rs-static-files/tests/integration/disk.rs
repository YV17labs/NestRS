//! Covers `src/disk.rs` — every file is resolved through its links and held
//! under the root, a directory answers with its index or not at all, and a
//! file changed on disk is served as it now is.

use nest_rs_static_files::StaticFilesConfig;
use nest_rs_testing::LogCapture;

use crate::{INDEX, NAVIGATION, SCRIPT, is_problem_404, serve, site, text, write};

const ESCAPED: &str = "a link under the static files' root resolves outside what it serves";

#[cfg(unix)]
#[tokio::test]
async fn a_link_leaving_the_root_is_refused_and_reported() {
    use std::os::unix::fs::symlink;

    let dir = site();
    let outside = tempfile::tempdir().unwrap();
    write(outside.path(), "passwd", "root:x:0:0\n");
    symlink(outside.path().join("passwd"), dir.path().join("passwd")).unwrap();
    symlink(outside.path(), dir.path().join("elsewhere")).unwrap();
    symlink(dir.path().join(".env"), dir.path().join("config.txt")).unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;
    let logs = LogCapture::install();

    for link in ["/passwd", "/elsewhere/passwd", "/config.txt"] {
        assert!(
            is_problem_404(app.http().get(link).send().await).await,
            "{link} resolves outside what the root serves"
        );
    }
    let escapes = logs.find(nest_rs_static_files::TARGET, ESCAPED);
    assert_eq!(escapes.len(), 3, "{:#?}", logs.events());
    assert!(escapes.iter().all(|event| event.level == "warn"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_staying_under_the_root_is_served() {
    use std::os::unix::fs::symlink;

    let dir = site();
    symlink(
        dir.path().join("assets/app.js"),
        dir.path().join("latest.js"),
    )
    .unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    let resp = app.http().get("/latest.js").send().await;
    resp.assert_status_is_ok();
    assert_eq!(text(resp).await, SCRIPT);
}

#[cfg(unix)]
#[tokio::test]
async fn a_directory_whose_index_leaves_the_root_is_refused_and_reported() {
    use std::os::unix::fs::symlink;

    let dir = site();
    let outside = tempfile::tempdir().unwrap();
    write(outside.path(), "secret.html", "<p>secret</p>\n");
    std::fs::create_dir_all(dir.path().join("leak")).unwrap();
    symlink(
        outside.path().join("secret.html"),
        dir.path().join("leak/index.html"),
    )
    .unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;
    let logs = LogCapture::install();

    for path in ["/leak", "/leak/"] {
        assert!(
            is_problem_404(app.http().get(path).send().await).await,
            "{path}'s index resolves outside what the root serves"
        );
    }
    let escapes = logs.find(nest_rs_static_files::TARGET, ESCAPED);
    assert_eq!(escapes.len(), 2, "{:#?}", logs.events());
    assert!(escapes.iter().all(|event| event.level == "warn"));
}

#[tokio::test]
async fn a_directory_answers_with_its_index_and_never_a_listing() {
    let dir = site();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    let docs = app.http().get("/docs").send().await;
    docs.assert_status_is_ok();
    docs.assert_content_type("text/html; charset=utf-8");
    assert!(text(docs).await.contains("<title>Publish docs</title>"));

    assert!(is_problem_404(app.http().get("/empty").send().await).await);
    assert!(is_problem_404(app.http().get("/assets").send().await).await);
    assert!(
        is_problem_404(app.http().get("/assets/app.js/x").send().await).await,
        "a file is no directory",
    );
}

#[tokio::test]
async fn a_file_changed_on_disk_is_served_as_it_now_is() {
    let dir = site();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    write(dir.path(), "assets/new.js", "export {};\n");
    let resp = app.http().get("/assets/new.js").send().await;
    resp.assert_status_is_ok();
    assert_eq!(text(resp).await, "export {};\n");
}

#[tokio::test]
async fn a_large_file_is_streamed_whole_and_in_part() {
    let dir = site();
    let bytes = Vec::from_fn(200_000, |i| (i % 251) as u8);
    std::fs::write(dir.path().join("assets/blob.bin"), &bytes).unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    let whole = app.http().get("/assets/blob.bin").send().await;
    whole.assert_status_is_ok();
    whole.assert_header("content-length", bytes.len().to_string());
    assert_eq!(whole.0.into_body().into_bytes().await.unwrap(), bytes);

    let part = app
        .http()
        .get("/assets/blob.bin")
        .header("range", "bytes=150000-150009")
        .send()
        .await;
    part.assert_status(nest_rs_http::StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        part.0.into_body().into_bytes().await.unwrap(),
        &bytes[150_000..150_010]
    );
}

#[cfg(unix)]
fn fifo(path: &std::path::Path) {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: a NUL-terminated path the call only reads.
    #[expect(unsafe_code, reason = "std has no mkfifo")]
    let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo");
}

#[cfg(unix)]
fn assert_no_error(logs: &LogCapture) {
    let events = logs.events();
    assert!(
        events.iter().all(|event| event.level != "error"),
        "{events:#?}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_under_the_root_is_no_file_and_never_blocks() {
    let dir = site();
    fifo(&dir.path().join("assets/pipe"));
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    let answered = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        app.http().get("/assets/pipe").send(),
    )
    .await
    .expect("opening a FIFO must not wait for a writer");
    assert!(is_problem_404(answered).await);
}

#[cfg(unix)]
#[tokio::test]
async fn an_index_that_is_no_file_is_no_index_and_never_blocks() {
    let dir = site();
    std::fs::create_dir_all(dir.path().join("nested/index.html")).unwrap();
    std::fs::create_dir_all(dir.path().join("piped")).unwrap();
    fifo(&dir.path().join("piped/index.html"));
    let app = serve(dir.path(), StaticFilesConfig::default()).await;
    let logs = LogCapture::install();

    for path in ["/nested", "/piped"] {
        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            app.http().get(path).send(),
        )
        .await
        .expect("opening a FIFO must not wait for a writer");
        assert!(is_problem_404(answered).await, "{path}");
    }
    let escapes = logs.find(nest_rs_static_files::TARGET, ESCAPED);
    assert!(escapes.is_empty(), "{:#?}", logs.events());
}

#[cfg(unix)]
#[tokio::test]
async fn a_socket_under_the_root_is_no_file() {
    use std::os::unix::net::UnixListener;

    let dir = site();
    std::fs::create_dir_all(dir.path().join("bound")).unwrap();
    let _asset = UnixListener::bind(dir.path().join("assets/app.sock")).unwrap();
    let _index = UnixListener::bind(dir.path().join("bound/index.html")).unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;
    let logs = LogCapture::install();

    for path in ["/assets/app.sock", "/bound"] {
        assert!(
            is_problem_404(app.http().get(path).send().await).await,
            "{path} is a socket"
        );
    }
    assert_no_error(&logs);
}

/// `/dev/tty` refuses an open by a process with no controlling terminal, as CI's is.
#[cfg(unix)]
#[tokio::test]
async fn a_device_under_the_root_is_no_file() {
    let app = serve(std::path::Path::new("/dev"), StaticFilesConfig::default()).await;
    let logs = LogCapture::install();

    let answered = app.http().get("/tty").send().await;
    assert!(is_problem_404(answered).await);
    assert_no_error(&logs);
}

/// A process waiting to write to a FIFO, which any open of its other end releases.
#[cfg(unix)]
struct WaitingWriter {
    pipe: std::path::PathBuf,
    released: std::sync::mpsc::Receiver<bool>,
    thread: std::thread::JoinHandle<()>,
}

#[cfg(unix)]
impl WaitingWriter {
    fn on(pipe: std::path::PathBuf) -> Self {
        fifo(&pipe);
        let (opened, released) = std::sync::mpsc::channel();
        let thread = std::thread::spawn({
            let pipe = pipe.clone();
            move || {
                let end = std::fs::OpenOptions::new().write(true).open(pipe);
                opened.send(end.is_ok()).unwrap();
            }
        });
        Self {
            pipe,
            released,
            thread,
        }
    }

    /// That no request opened the FIFO, then its writer let go.
    fn assert_still_waiting(self) {
        use std::os::unix::fs::OpenOptionsExt;
        use std::time::Duration;

        let waited = self.released.recv_timeout(Duration::from_millis(50));
        assert!(
            waited.is_err(),
            "a request opened {} and released its writer",
            self.pipe.display()
        );
        let _reader = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.pipe)
            .unwrap();
        assert_eq!(self.released.recv_timeout(Duration::from_secs(5)), Ok(true));
        self.thread.join().unwrap();
    }
}

/// The fallback on, which a navigation to a missing name reaches.
#[cfg(unix)]
fn falling_back() -> StaticFilesConfig {
    StaticFilesConfig {
        spa_fallback: true,
        ..StaticFilesConfig::default()
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_request_for_a_fifo_never_opens_it() {
    let dir = site();
    std::fs::create_dir_all(dir.path().join("piped")).unwrap();
    let asset = WaitingWriter::on(dir.path().join("assets/pipe"));
    let index = WaitingWriter::on(dir.path().join("piped/index.html"));
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    for _ in 0..20 {
        for path in ["/assets/pipe", "/piped"] {
            for request in [app.http().get(path), app.http().head(path)] {
                assert!(is_problem_404(request.send().await).await, "{path}");
            }
        }
    }
    asset.assert_still_waiting();
    index.assert_still_waiting();
}

#[cfg(unix)]
#[tokio::test]
async fn a_navigation_to_what_is_no_file_falls_back_to_the_index() {
    let dir = site();
    let asset = WaitingWriter::on(dir.path().join("assets/pipe"));
    let _socket = std::os::unix::net::UnixListener::bind(dir.path().join("assets/socket")).unwrap();
    let app = serve(dir.path(), falling_back()).await;
    let logs = LogCapture::install();

    for _ in 0..20 {
        for path in ["/assets/pipe", "/assets/socket"] {
            let page = app.http().get(path).header("accept", NAVIGATION).send();
            let page = page.await;
            page.assert_status_is_ok();
            assert_eq!(text(page).await, INDEX, "{path}");
        }
        let head = app.http().head("/assets/pipe").header("accept", NAVIGATION);
        head.send().await.assert_status_is_ok();
    }
    asset.assert_still_waiting();
    assert_no_error(&logs);
}

#[cfg(unix)]
#[tokio::test]
async fn a_fallback_whose_index_is_no_file_answers_404_and_never_opens_it() {
    let dir = site();
    let index = dir.path().join("index.html");
    std::fs::remove_file(&index).unwrap();
    let writer = WaitingWriter::on(index.clone());
    let app = serve(dir.path(), falling_back()).await;
    let logs = LogCapture::install();

    for _ in 0..20 {
        for path in ["/settings/profile", "/"] {
            for request in [app.http().get(path), app.http().head(path)] {
                let answered = request.header("accept", NAVIGATION).send().await;
                assert!(is_problem_404(answered).await, "{path} over a FIFO");
            }
        }
    }
    writer.assert_still_waiting();

    std::fs::remove_file(&index).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(&index).unwrap();
    for path in ["/settings/profile", "/"] {
        let answered = app.http().get(path).header("accept", NAVIGATION).send();
        assert!(is_problem_404(answered.await).await, "{path} over a socket");
    }
    assert_no_error(&logs);
}

#[cfg(unix)]
#[tokio::test]
async fn a_directory_that_may_be_entered_but_not_listed_answers_its_index() {
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::PermissionsExt;

    let dir = site();
    let docs = dir.path().join("docs");
    set_permissions(&docs, Permissions::from_mode(0o311)).unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    let resp = app.http().get("/docs").send().await;
    set_permissions(&docs, Permissions::from_mode(0o755)).unwrap();
    resp.assert_status_is_ok();
    assert!(text(resp).await.contains("<title>Publish docs</title>"));
}

#[cfg(unix)]
#[tokio::test]
async fn what_the_deployment_got_wrong_answers_500_and_is_reported() {
    use std::fs::{Permissions, set_permissions};
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = site();
    write(dir.path(), "shut/index.html", "<p>shut</p>\n");
    for file in ["assets/app.js", "shut/index.html"] {
        set_permissions(dir.path().join(file), Permissions::from_mode(0o000)).unwrap();
        assert!(
            std::fs::File::open(dir.path().join(file)).is_err(),
            "{file} must refuse the process: this test cannot run as root"
        );
    }
    symlink(dir.path().join("there"), dir.path().join("back")).unwrap();
    symlink(dir.path().join("back"), dir.path().join("there")).unwrap();
    let app = serve(dir.path(), StaticFilesConfig::default()).await;

    for path in ["/assets/app.js", "/shut", "/back"] {
        let logs = LogCapture::install();
        let answered = app.http().get(path).send().await.0.status();
        assert_eq!(
            answered,
            nest_rs_http::StatusCode::INTERNAL_SERVER_ERROR,
            "{path}"
        );
        let line = logs.expect_one(nest_rs_http::target::HTTP, "request failed");
        assert_eq!(line.level, "error", "{path}");
    }
}
