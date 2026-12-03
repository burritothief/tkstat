//! State transitions that span multiple CLI invocations.

mod support;
use std::io::Write;
use support::*;

#[test]
fn streaming_requests_cost_the_same_at_every_sync_boundary() {
    let observations = [12, 37, 20]
        .map(|tokens| assistant_line("request", "session", "claude-opus-4-6", 10, tokens));
    let mut baseline = None;
    for split in 0..=observations.len() {
        let root = temp_root("streaming");
        let projects = root.join("projects");
        fs::create_dir_all(&projects).unwrap();
        let db = root.join("usage.db");
        let args = [
            "--db",
            db.to_str().unwrap(),
            "--data-dir",
            projects.to_str().unwrap(),
            "--provider",
            "claude",
            "--json",
        ];
        let path = projects.join("log.jsonl");
        let mut file = fs::File::create(&path).unwrap();
        for chunk in [&observations[..split], &observations[split..]] {
            for line in chunk {
                writeln!(file, "{line}").unwrap();
            }
            assert_success(&run_tkstat(&root, args));
        }
        drop(file);
        let report = parse_stdout_json(&run_tkstat(&root, args));
        assert_eq!(report[0]["output_tokens"], 37);
        assert_eq!(report[0]["request_count"], 1);
        assert!(report[0]["cost_usd"].as_f64().unwrap() > 0.0);
        assert_eq!(&report, baseline.get_or_insert_with(|| report.clone()));
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn rebuild_is_scoped_and_rolls_back_on_failure() {
    let root = temp_root("rebuild");
    let projects = make_claude_fixture(&root);
    let codex = make_codex_fixture(&root);
    let db = root.join("usage.db");
    let base = [
        "--db",
        db.to_str().unwrap(),
        "--data-dir",
        projects.to_str().unwrap(),
    ];
    assert_success(&run_tkstat(&root, base));
    let counts = || {
        let conn = Connection::open(&db).unwrap();
        conn.query_row("SELECT (SELECT COUNT(*) FROM token_usage WHERE provider='claude-code'), (SELECT COUNT(*) FROM token_usage WHERE provider='codex'), (SELECT COUNT(*) FROM file_state), (SELECT COUNT(*) FROM usage_costs)", [], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?))).unwrap()
    };
    let before = counts();
    assert!(before.0 > 0 && before.1 > 0);
    assert_success(&run_tkstat(
        &root,
        base.into_iter()
            .chain(["--provider", "claude", "--force-update"]),
    ));
    assert_eq!(counts(), before);
    fs::remove_dir_all(codex.join("sessions")).unwrap();
    fs::write(
        projects.join("extra.jsonl"),
        assistant_line("new", "s", "claude-opus-4-6", 1, 1),
    )
    .unwrap();
    assert_failure(&run_tkstat(
        &root,
        base.into_iter().chain(["--force-update"]),
    ));
    assert_eq!(counts(), before);
    fs::write(projects.join("broken.jsonl"), "broken\n").unwrap();
    assert_failure(&run_tkstat(
        &root,
        base.into_iter()
            .chain(["--provider", "claude", "--force-update"]),
    ));
    assert_eq!(counts(), before);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn validate_before_creating_or_mutating_a_database() {
    let root = temp_root("schema-guard");
    let db = root.join("usage.db");
    let base = ["--db", db.to_str().unwrap()];
    let bad = run_tkstat(
        &root,
        base.into_iter()
            .chain(["--force-update", "--columns", "bad"]),
    );
    assert_eq!(bad.status.code(), Some(2));
    assert!(!db.exists());
    for version in ["99", "'broken'"] {
        Connection::open(&db).unwrap().execute_batch(&format!("CREATE TABLE schema_version(version); INSERT INTO schema_version VALUES ({version})")).unwrap();
        let before = fs::read(&db).unwrap();
        assert_failure(&run_tkstat(
            &root,
            base.into_iter().chain(["--force-update"]),
        ));
        assert_eq!(before, fs::read(&db).unwrap());
        let doctor = run_tkstat(&root, base.into_iter().chain(["--doctor"]));
        assert_failure(&doctor);
        if version == "99" {
            assert!(String::from_utf8_lossy(&doctor.stdout).contains("upgrade tkstat"));
        }
        fs::remove_file(&db).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn offline_default_report_marks_only_unpriced_rows_and_keeps_numeric_exports_strict() {
    let root = temp_root("first-use");
    let config = root.join("claude-config/projects");
    fs::create_dir_all(&config).unwrap();
    let db = root.join("usage.db");
    let base = ["--db", db.to_str().unwrap()];
    let line = assistant_line("known", "s", "claude-opus-4-6", 10, 20);
    fs::write(config.join("known.jsonl"), &line).unwrap();
    let report = run_tkstat(&root, base);
    assert_success(&report);
    assert!(String::from_utf8_lossy(&report.stdout).contains('$'));
    fs::write(
        config.join("unknown.jsonl"),
        line.replace("known", "other")
            .replace("claude-opus-4-6", "future-model")
            .replace("2026-04-07", "2026-04-08"),
    )
    .unwrap();
    let report = run_tkstat(&root, base);
    assert_success(&report);
    let table = String::from_utf8_lossy(&report.stdout);
    assert!(
        table
            .lines()
            .any(|line| line.contains("2026-04-07") && line.contains('$'))
    );
    assert!(
        table
            .lines()
            .any(|line| line.contains("2026-04-08") && line.contains("N/A"))
    );
    assert!(table.lines().last().unwrap().contains("N/A"));
    for flag in ["--json", "--csv", "--budget"] {
        let output = run_tkstat(
            &root,
            base.into_iter()
                .chain([flag, "--begin", "2026-04-07", "--end", "2026-04-08"]),
        );
        assert_failure(&output);
        assert!(output.stdout.is_empty());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn session_footer_counts_distinct_sessions_inside_displayed_groups() {
    let root = temp_root("distinct-sessions");
    let config = root.join("claude-config/projects");
    fs::create_dir_all(&config).unwrap();
    let db = root.join("usage.db");
    let records = [("01", "old"), ("02", "shared"), ("03", "shared")].map(|(day, session)| {
        assistant_line(day, session, "claude-opus-4-6", 1, 1)
            .replace("2026-04-07", &format!("2026-04-{day}"))
    });
    fs::write(config.join("log.jsonl"), records.join("\n")).unwrap();
    let args = [
        "--db",
        db.to_str().unwrap(),
        "--columns",
        "sessions",
        "--limit",
        "2",
    ];
    let output = run_tkstat(&root, args);
    assert_success(&output);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .last()
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>(),
        ["total", "1"]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn codex_append_resumes_both_legacy_offsets_and_saved_context() {
    let root = temp_root("codex-resume");
    let codex = make_codex_fixture(&root);
    let db = root.join("usage.db");
    let args = [
        "--db",
        db.to_str().unwrap(),
        "--provider",
        "codex",
        "--by-model",
        "--json",
    ];
    assert_success(&run_tkstat(&root, args));
    let path = codex.join("sessions/2026/05/24/synthetic-codex-session.jsonl");
    let usage = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .to_owned();
    // Simulate a real v15 cursor. The first append must replay the old prefix once.
    Connection::open(&db).unwrap().execute_batch("ALTER TABLE file_state DROP COLUMN parser_context; UPDATE schema_version SET version=15").unwrap();
    for n in 1..=2 {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(
            file,
            "{}",
            usage.replace("04.988", &format!("0{}.988", 4 + n))
        )
        .unwrap();
        drop(file);
        let report = run_tkstat(&root, args);
        assert_success(&report);
        assert_eq!(parse_stdout_json(&report)[0]["request_count"], 1 + n);
        let conn = Connection::open(&db).unwrap();
        let checkpoint: (String, i64) = conn
            .query_row(
                "SELECT parser_context,last_byte_offset FROM file_state",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(checkpoint.0.contains("gpt-5.5"));
        assert_eq!(checkpoint.1 as u64, fs::metadata(&path).unwrap().len());
    }
    fs::remove_dir_all(root).unwrap();
}
