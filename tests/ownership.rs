#![cfg(target_os = "linux")]
use fluxterm::monitor::Snapshot;
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
#[test]
fn six_vendor_probe() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    let write = |path: &str, text: &str| {
        let file = base.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o755)).unwrap();
    };
    let id = "a".repeat(64);
    for pid in 101..=106 {
        write(&format!("proc/{pid}/comm"), &format!("worker-{pid}\n"));
        write(
            &format!("proc/{pid}/cgroup"),
            &format!("0::/system.slice/docker-{id}.scope\n"),
        );
    }
    write("proc/107/comm", "daemon\n");
    write("proc/107/cgroup", "0::/system.slice/daemon.service\n");
    write(
        "docker",
        &format!("#!/bin/sh\necho '{id}|sglang|running'\n"),
    );
    write("podman", "#!/bin/sh\nexit 0\n");
    write(
        "nvidia-smi",
        r#"#!/bin/sh
case "$1" in
 --query-gpu=*) echo '0, GPU-x, NVIDIA H100, 10, 4096, 81920, 85, 700, 42';;
 *) echo 'GPU-x, 101, 512';;
esac
"#,
    );
    for (idx, v, pid) in [(2, "0x1002", 102), (7, "0x1d94", 103)] {
        let card = format!("sys/class/drm/card{idx}/device");
        let gpu = 800 + idx;
        write(&format!("{card}/vendor"), &format!("{v}\n"));
        write(&format!("{card}/device"), "0xabcd\n");
        write(&format!("{card}/gpu_busy_percent"), "10\n");
        write(&format!("{card}/drm/renderD{}", 128 + idx), "");
        let n = format!("sys/class/kfd/kfd/topology/nodes/{idx}");
        write(&format!("{n}/gpu_id"), &format!("{gpu}\n"));
        write(
            &format!("{n}/properties"),
            &format!("drm_render_minor {}\n", 128 + idx),
        );
        write(
            &format!("sys/class/kfd/kfd/proc/{pid}/vram_{gpu}"),
            &format!("{}\n", idx * 1048576),
        );
    }
    write(
        "npu-smi",
        r#"#!/bin/sh
echo '| 0 910B2 | OK | 268 49 NA |'
echo '| 0 | 0000:01:00.0 | 75 1024 / 65536 |'
echo '| NPU Chip | Process id | Process name | Process memory(MB) |'
echo '| 0 0 | 104 | python | 128 |'
echo '| 0 1 | 104 | python | 256 |'
echo '| 0 0 | 107 | daemon | 16 |'
"#,
    );
    write(
        "xpu_smi",
        r#"#!/bin/sh
echo '| Fan Temp | Memory-Usage | XPU-Util |'
echo '| 0 P800 OAM N/A | 0000:01:00.0 | 0 |'
echo '| N/A 41C N/A 80W / 400W | 1000MiB / 98304MiB | 34% Default |'
echo '| Processes: |'
echo '| XPU XI CI PID Type Process name XPU Memory |'
echo '| 0 N/A N/A 105 C python private-arg 432MiB |'
"#,
    );
    write(
        "cnmon",
        r#"#!/bin/sh
echo '| 0 / MLU370-X8 v1.0 | 0000:01:00.0 | 42% N/A |'
echo '| 0% 44C 111 W/ 250 W | 1024 MiB/ 16384 MiB | FULL Default |'
echo '| Card VF PID Command Line MLU Memory Usage |'
echo '| 0 / 106 /app/python private-arg 256 MiB |'
echo '| 0 / 108 /app/python private-arg 62 MiB |'
"#,
    );
    let script = include_str!("../probe.sh")
        .replace("/sys/", &format!("{}/sys/", base.display()))
        .replace("\"/proc/", &format!("\"{}/proc/", base.display()));
    write("probe", &script);
    let out = Command::new("sh")
        .arg(base.join("probe"))
        .env("PATH", format!("{}:/usr/bin:/bin", base.display()))
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    assert!(!log.contains("private-arg") && !log.contains("docker-aaa"));
    let s = Snapshot::parse(&log);
    assert_eq!(s.devices.len(), 6, "{log}");
    for (key, pid, mib) in [
        ("GPU-x", 101, 512.),
        ("AMD-2", 102, 2.),
        ("DCU-7", 103, 7.),
        ("NPU-0", 104, 384.),
        ("XPU-0", 105, 432.),
        ("MLU-0", 106, 256.),
    ] {
        let d = s.devices.iter().find(|d| d.key == key).unwrap();
        assert!(!d.owners.is_empty(), "{key}: {log}");
        let g = &d.owners[0];
        assert_eq!(g.label, "sglang · docker", "{log}");
        assert_eq!(g.processes[0].name, format!("worker-{pid}"));
        assert_eq!(g.processes[0].pid, pid);
        assert_eq!(g.processes[0].mib, Some(mib));
    }
    assert_eq!(s.devices[3].owners[1].label, "宿主机");
    assert_eq!(s.devices[5].owners[1].label, "归属未知");
    assert!(s.containers[0].vram.contains("XPU #0 432 MiB"));
    fs::remove_dir_all(base.join("sys/class/drm")).unwrap();
    write(
        "hy-smi",
        r#"#!/bin/sh
case "$1" in
 --showbus) echo 'DCU[3] : PCI Bus: 0000:81:00.0';;
 --showpids) echo 'PID PROCESS NAME DCU(s) VRAM USED'; echo '103 worker 1 999999';;
 *) echo 'DCU Temp AvgPwr Perf PwrCap VRAM% DCU% Mode'; echo '3 42.0c 188.0W auto 400.0W 41% 71% auto';;
esac
"#,
    );
    write(
        "sys/class/kfd/kfd/topology/nodes/7/properties",
        "location_id 33024\ndomain 0\n",
    );
    write(
        "amd-smi",
        r#"#!/bin/sh
echo 'GPU: 6'
if [ "$1" = metric ];then echo ' GFX_ACTIVITY: 49 %'; else echo ' PID: 102'; echo ' VRAM_MEM: 2.0 GB';fi
"#,
    );
    let out = Command::new("sh")
        .arg(base.join("probe"))
        .env("PATH", format!("{}:/usr/bin:/bin", base.display()))
        .output()
        .unwrap();
    let log = String::from_utf8(out.stdout).unwrap();
    let s = Snapshot::parse(&log);
    assert!(s.containers[0].vram.contains("DCU #3 7 MiB"), "{log}");
    assert!(s.containers[0].vram.contains("AMD #6 2.00 GiB"), "{log}");
}
