use fluxterm::{Session, monitor};
use std::{thread, time::Duration};
#[test]
#[ignore = "run via tests/ssh.sh on Linux with loopback sshd"]
fn transport() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let snap = rt.block_on(monitor::sample("lab")).unwrap();
    assert!(snap.ram.contains("GiB"));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let mut pane = Session::open("lab", tx).unwrap();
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
