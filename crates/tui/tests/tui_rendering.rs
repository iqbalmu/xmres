use std::path::PathBuf;
use std::time::Instant;

use chrono::Utc;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use tempfile::tempdir;
use tokio::sync::mpsc;
use uuid::Uuid;
use xmres_core::{
    AssertionResult, AuthConfig, Collection, Environment, ExecutionResult, HttpMethod,
    ProjectConfig, RequestBody, RequestSpec, ResponseData,
};
use xmres_http_client::HttpClient;
use xmres_tui::events::actions::{AsyncEvent, RuntimeCtx};
use xmres_tui::events::{handle_key, handle_paste};
use xmres_tui::state::{
    AppState, BodyKind, FocusPane, InputMode, ModalState, RequestField, RequestTab, ResponseTab,
};
use xmres_tui::theme::ThemeKind;
use xmres_tui::views;

fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
    let buf = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn sample_state() -> AppState {
    let mut env = Environment {
        name: "local".into(),
        ..Default::default()
    };
    env.variables
        .insert("base_url".into(), "https://api.example.test".into());

    let col = Collection {
        id: "users".into(),
        name: "Users".into(),
        description: None,
        requests: vec![
            RequestSpec {
                id: "users.list".into(),
                name: "List Users".into(),
                method: HttpMethod::Get,
                url: "{{base_url}}/users".into(),
                auth: AuthConfig::Bearer {
                    token: "super-secret-token".into(),
                },
                ..Default::default()
            },
            RequestSpec {
                id: "users.create".into(),
                name: "Create User".into(),
                method: HttpMethod::Post,
                url: "{{base_url}}/users".into(),
                body: RequestBody::Json(r#"{"name":"ada"}"#.into()),
                ..Default::default()
            },
        ],
    };

    let mut state = AppState::new(ProjectConfig::default(), vec![env], vec![col], true);
    state.tab_mut().root = PathBuf::from("/tmp/xmres-test");
    state
}

#[test]
fn renders_resolved_url_preview_and_collapsible_collections() {
    let mut state = sample_state();
    let backend = TestBackend::new(120, 34);
    let mut terminal = Terminal::new(backend).unwrap();

    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let rendered = buffer_text(&terminal);

    // Regression check: resolved URL preview must NOT be overwritten by divider.
    assert!(
        rendered.contains("https://api.example.test/users"),
        "expected resolved URL preview in output:\n{rendered}"
    );
    assert!(rendered.contains("Users (2)"));
    assert!(rendered.contains("List Users"));
    assert!(rendered.contains("Create User"));
}

#[test]
fn responsive_narrow_layout_and_all_themes_render_cleanly() {
    let mut state = sample_state();
    state.focus = FocusPane::Request;

    for theme in [
        ThemeKind::Dark,
        ThemeKind::Light,
        ThemeKind::Ansi,
        ThemeKind::NoColor,
    ] {
        state.theme_kind = theme;
        let backend = TestBackend::new(80, 22);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| views::draw(f, &mut state)).unwrap();

        // Sidebar auto-hides below 96 columns when not focused on Collections.
        assert_eq!(state.layout.collections_pane.width, 0);
        let text = buffer_text(&terminal);
        assert!(text.contains("[2] Request"));
        assert!(text.contains("[3] Response"));
    }
}

#[test]
fn renders_response_ttfb_formatted_size_assertions_masked_curl_and_unicode_search() {
    let mut state = sample_state();
    let big_body = format!(
        "{{\"city\":\"İstanbul\",\"items\":[\"{}\"]}}",
        "a".repeat(2048)
    );
    let bytes = big_body.into_bytes();
    let len = bytes.len();

    let tab = state.tab_mut();
    tab.last_result = Some(ExecutionResult {
        id: Uuid::new_v4(),
        timestamp: Utc::now(),
        request_id: Some("users.list".into()),
        request_name: "List Users".into(),
        method: HttpMethod::Get,
        resolved_url: "https://api.example.test/users".into(),
        response: Some(ResponseData {
            status: 200,
            status_text: "OK".into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: bytes,
            size_bytes: len,
            duration_ms: 95,
            ttfb_ms: Some(32),
            timing: None,
            truncated: false,
            protocol: "HTTP/1.1".into(),
            cookies: vec![],
        }),
        error: None,
        assertions: vec![
            AssertionResult {
                expression: "status == 200".into(),
                passed: true,
                message: "actual `200`".into(),
            },
            AssertionResult {
                expression: "body.items.length == 5".into(),
                passed: false,
                message: "expected `5`, got `1`".into(),
            },
        ],
        duration_ms: 95,
    });
    tab.response_search_query = "items".into();

    let backend = TestBackend::new(120, 34);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let body_out = buffer_text(&terminal);
    assert!(body_out.contains("TTFB 32ms"));
    assert!(body_out.contains("KB"));
    assert!(body_out.contains("✗1/2"));

    // Switch to Tests tab
    state.tab_mut().response_tab = ResponseTab::Tests;
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let tests_out = buffer_text(&terminal);
    assert!(tests_out.contains("✓ PASS"));
    assert!(tests_out.contains("✗ FAIL"));

    // Switch to cURL tab -> inline bearer token must be redacted
    state.tab_mut().response_tab = ResponseTab::Curl;
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let curl_out = buffer_text(&terminal);
    assert!(curl_out.contains("Bearer ***"));
    assert!(!curl_out.contains("super-secret-token"));

    // Loading spinner view
    state.tab_mut().is_loading = true;
    state.tab_mut().loading_started = Some(Instant::now());
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let loading_out = buffer_text(&terminal);
    assert!(loading_out.contains("Waiting for response"));
}

#[test]
fn insert_ctrl_w_paste_format_undo_and_unsaved_quit_guard_work() {
    let dir = tempdir().unwrap();
    let (mut runtime, _) = RuntimeCtx::open_dir(dir.path()).unwrap();
    let client = HttpClient::new();
    let (tx, _rx) = mpsc::unbounded_channel::<AsyncEvent>();

    let mut state = sample_state();
    state.focus = FocusPane::Request;
    state.tab_mut().active_field = RequestField::Url;

    // Paste in NORMAL mode must NOT quit when text contains 'q'.
    handle_paste("qddrrr", &mut state);
    assert!(!state.should_quit);

    // Enter Insert mode on URL and press Ctrl+W -> deletes word, does NOT close tab!
    state.mode = InputMode::Insert;
    handle_key(
        press(KeyCode::Char('w'), KeyModifiers::CONTROL),
        None,
        &mut state,
        &client,
        &mut runtime,
        &tx,
    )
    .unwrap();
    assert_eq!(state.tabs.len(), 1, "Ctrl+W in Insert mode must not close tab");
    assert_eq!(state.tab().url_buf.as_str(), "{{base_url}}/");
    assert!(state.tab().is_dirty());

    // Paste JSON into Body, format with Ctrl+F, undo with Ctrl+Z.
    state.tab_mut().active_field = RequestField::TabContent;
    state.tab_mut().request_tab = RequestTab::Body;
    state.tab_mut().body_kind = BodyKind::Json;
    handle_paste(r#"{"a":1,"b":2}"#, &mut state);
    assert_eq!(state.tab().body_buf.as_str(), r#"{"a":1,"b":2}"#);

    handle_key(
        press(KeyCode::Char('f'), KeyModifiers::CONTROL),
        None,
        &mut state,
        &client,
        &mut runtime,
        &tx,
    )
    .unwrap();
    assert!(state.tab().body_buf.as_str().contains('\n'));

    handle_key(
        press(KeyCode::Char('z'), KeyModifiers::CONTROL),
        None,
        &mut state,
        &client,
        &mut runtime,
        &tx,
    )
    .unwrap();
    assert_eq!(state.tab().body_buf.as_str(), r#"{"a":1,"b":2}"#);

    // Exit Insert mode and press 'q' -> opens ConfirmUnsaved instead of quitting immediately.
    state.mode = InputMode::Normal;
    handle_key(
        press(KeyCode::Char('q'), KeyModifiers::NONE),
        None,
        &mut state,
        &client,
        &mut runtime,
        &tx,
    )
    .unwrap();
    assert!(!state.should_quit);
    assert!(matches!(state.modal, ModalState::ConfirmUnsaved { .. }));
}

#[test]
fn modals_render_cleanly_on_short_terminals() {
    let mut state = sample_state();
    let backend = TestBackend::new(72, 18);
    let mut terminal = Terminal::new(backend).unwrap();

    state.modal = ModalState::Help { scroll: 2 };
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    assert!(buffer_text(&terminal).contains("xmres Help"));

    state.open_env_manager();
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    assert!(buffer_text(&terminal).contains("Environment Manager"));

    state.modal = ModalState::History {
        entries: vec![],
        selected: 0,
        search: Default::default(),
        searching: false,
        detail_scroll: 0,
    };
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    assert!(buffer_text(&terminal).contains("Execution History"));
}

#[test]
fn multipart_body_roundtrips_and_renders_in_tui() {
    let mut state = sample_state();
    let tab = state.tab_mut();
    tab.request_tab = RequestTab::Body;
    tab.body_kind = BodyKind::Multipart;
    tab.body_buf
        .set_text("title=Invoice\nfile=@./invoice.pdf;type=application/pdf");
    tab.apply_forms_to_request();

    let RequestBody::Multipart(fields) = &state.tab().current_request.body else {
        panic!("expected RequestBody::Multipart");
    };
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].name, "title");
    assert!(!fields[0].is_file);
    assert_eq!(fields[1].name, "file");
    assert!(fields[1].is_file);
    assert_eq!(fields[1].value, "./invoice.pdf");
    assert_eq!(fields[1].content_type.as_deref(), Some("application/pdf"));

    let backend = TestBackend::new(120, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| views::draw(f, &mut state)).unwrap();
    let rendered = buffer_text(&terminal);
    assert!(rendered.contains("Multipart"));
    assert!(rendered.contains("file=@./invoice.pdf"));
}
