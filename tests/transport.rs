use fluxterm::{Session, monitor};
use std::{thread, time::Duration};
#[test]
#[ignore = "run via tests/ssh.sh on Linux with loopback sshd"]
fn transport() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let home = std::path::PathBuf::from(std::env::var_os("FT_CONFIG_HOME").unwrap());
    let hosts = fluxterm::config::Hosts::load(&home);
    let alias = hosts.names.iter().find(|name| *name == "lab").unwrap();
    assert!(hosts.names.iter().any(|name| name == "compute"));
    // Exercise the shell integration before moving the sole test key.
    manual_hops(&rt, &home);
    let snap = rt.block_on(monitor::sample(alias)).unwrap();
    assert!(snap.capacity.contains("GiB"));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let mut pane = Session::open(alias, tx).unwrap();
    let link = pane.link.clone().unwrap();
    for _ in 0..100 {
        if link.socket().exists() {
            break;
        }
        thread::sleep(Duration::from_millis(40))
    }
    assert!(
        link.socket().exists(),
        "{}",
        pane.lines()
            .iter()
            .flatten()
            .map(|c| c.0)
            .collect::<String>()
    );
    // Force the second channel to use the established authenticated connection.
    std::fs::rename(
        std::env::var("FT_TEST_KEY").unwrap(),
        std::env::var("FT_HIDDEN_KEY").unwrap(),
    )
    .unwrap();
    let remote = rt
        .block_on(monitor::sample_via(alias, Some(&link)))
        .unwrap();
    assert_eq!(remote.node, snap.node);
    assert!(remote.models.iter().any(|m| m == "H100"), "{remote:?}");
    println!("SSH GPU sample verified using only the existing connection");
    if let Ok(id) = std::env::var("FT_TEST_CONTAINER") {
        use monitor::Action::*;
        assert_eq!(std::env::var("GITHUB_ACTIONS").unwrap(), "true");
        assert_eq!(std::env::var("FT_RUNNER").unwrap(), "github-hosted");
        let name = std::env::var("FT_TEST_NAME").unwrap();
        let replacement = std::env::var("FT_TEST_REPLACEMENT").unwrap();
        assert_eq!(name, format!(
            "fluxterm-test-{}-{}",
            std::env::var("GITHUB_RUN_ID").unwrap(),
            std::env::var("GITHUB_RUN_ATTEMPT").unwrap(),
        ));
        assert_ne!(id, replacement);
        for (cid, expected) in [(&id, format!("/{name}")), (&replacement, format!("/{name}-new"))] {
            assert_eq!(cid.len(), 64);
            assert!(cid.bytes().all(|b| b.is_ascii_hexdigit()));
            assert_eq!(docker(&["inspect", "--format", "{{.Name}}", cid]), expected);
        }
        for (action, running) in [
            (Start, true),
            (Restart, true),
            (Stop, false),
            (Start, true),
            (Kill, false),
        ] {
            let mut state = rt
                .block_on(monitor::sample_via(alias, Some(&link)))
                .unwrap();
            let c = state
                .containers
                .iter_mut()
                .find(|c| c.id == id && c.name == name && c.engine == "docker")
                .expect("CI container");
            rt.block_on(monitor::control(alias, Some(&link), c, action))
                .unwrap();
            assert_eq!(
                docker(&["inspect", "--format", "{{.State.Running}}", &id]),
                running.to_string()
            );
            println!("SSH Docker {action:?} verified");
            if matches!(action, Restart) {
                let screen = pinned_shell(alias, &link, &name, &id);
                assert!(screen.contains("pin-original-63"), "{screen}");
                println!("SSH pinned exec verified on the authenticated connection");
            }
        }
        // The first container is stopped. Reuse its display name on a
        // different live container, without touching anything outside the fixture.
        docker(&["rename", &id, &format!("{name}-retired")]);
        docker(&["rename", &replacement, &name]);
        docker(&["start", &replacement]);
        let live = pinned_shell(alias, &link, &name, &replacement);
        assert!(live.contains("pin-replacement-63"), "{live}");
        let stale = pinned_shell(alias, &link, &name, &id);
        assert!(!stale.contains("pin-replacement-63"), "{stale}");
        assert!(stale.contains("not running") || stale.contains("stopped container"), "{stale}");
        println!("SSH pinned exec rejected the stopped ID despite name reuse");
    }
    pane.send("echo flux-$((9*7))\rexit\r");
    let mut screen = String::new();
    for _ in 0..300 {
        thread::sleep(Duration::from_millis(20));
        if rx.try_recv().is_ok() {
            pane.poll();
            screen = pane.lines().iter().flatten().map(|cell| cell.0).collect();
            if screen.contains("flux-63") {
                return;
            }
        }
    }
    panic!("missing remote output {screen}");
}

fn docker(args: &[&str]) -> String {
    let result = std::process::Command::new("docker").args(args).output().unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

fn pinned_shell(alias: &str, link: &fluxterm::ssh::Link, name: &str, id: &str) -> String {
    let (wake, _rx) = tokio::sync::mpsc::channel(1);
    let mut pane = Session::connect_pinned(
        alias,
        ("docker".into(), name.into()),
        id.to_owned(),
        wake,
        Some(link.clone()),
    ).unwrap();
    assert_eq!(pane.container_id.as_deref(), Some(id));
    assert_eq!(pane.link.as_ref().unwrap().socket(), link.socket());
    // Only an executed command, not terminal echo, can produce the expected marker.
    for tick in 0..400 {
        thread::sleep(Duration::from_millis(25));
        pane.poll();
        if pane.ended {
            return pane.lines().iter().flatten().map(|cell| cell.0).collect();
        }
        if tick % 40 == 10 {
            pane.send("echo pin-$FT_PIN_SAMPLE-$((9*7)); exit\r");
        }
    }
    panic!("pinned shell did not exit");
}

// The loopback shells share an isolated fixture directory. A checkpoint
// acknowledges actual shell execution, independent of echo or prompt format.
fn checkpoint(pane: &mut Session, home: &std::path::Path, tag: &str, command: &str) {
    pane.send(&format!(
        "export PATH=\"$FT_CONFIG_HOME:$PATH\"; {command} && touch \"$FT_CONFIG_HOME/{tag}\"\r"
    ));
    wait_for(home, tag);
}

fn wait_for(home: &std::path::Path, tag: &str) {
    for _ in 0..250 {
        thread::sleep(Duration::from_millis(40));
        if home.join(tag).is_file() {
            return;
        }
    }
    panic!("shell did not reach {tag}");
}

fn route(rt: &tokio::runtime::Runtime, pane: &Session, expected: &[&str]) {
    let snap = rt.block_on(async {
        tokio::time::timeout(
            Duration::from_secs(25),
            monitor::sample_tracked(&pane.host, pane.link.as_ref(), pane.tracking()),
        )
        .await
        .expect("monitor timed out")
        .expect("monitor transport failed")
    });
    assert_eq!(snap.hops, expected, "unexpected route to {}", snap.node);
    if let Some(node) = expected.last() {
        assert_eq!(snap.node, format!("ft-{node}"));
        assert!(snap.models.iter().any(|model| model == "H100"));
    } else {
        assert!(!snap.node.starts_with("ft-"));
    }
    println!("SSH track {:?} -> {}", snap.hops, snap.node);
}

fn manual_hops(rt: &tokio::runtime::Runtime, home: &std::path::Path) {
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let mut pane = Session::open("local", tx).unwrap();
    checkpoint(&mut pane, home, "local-ready", "echo 'ssh lab'");
    route(rt, &pane, &[]);
    pane.send("ssh lab; touch \"$FT_CONFIG_HOME/local-restored\"\r");
    checkpoint(&mut pane, home, "lab-ready", "true");
    route(rt, &pane, &["lab"]);
    checkpoint(&mut pane, home, "one-shot", "ssh compute true");
    route(rt, &pane, &["lab"]);
    checkpoint(&mut pane, home, "login-failed", "! ssh failed");
    route(rt, &pane, &["lab"]);
    pane.send("ssh compute; touch \"$FT_CONFIG_HOME/lab-restored\"\r");
    checkpoint(&mut pane, home, "compute-ready", "echo exit");
    route(rt, &pane, &["lab", "compute"]);
    pane.send("exit\r");
    wait_for(home, "lab-restored");
    route(rt, &pane, &["lab"]);
    pane.send("exit\r");
    wait_for(home, "local-restored");
    route(rt, &pane, &[]);
    pane.send("exit\r");
}
