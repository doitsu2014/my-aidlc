//! How busy the machine of the hub is: CPU, memory, the disk that holds the hub, and NVIDIA GPUs.
//! A part that cannot be read is `null`; the others still have their numbers. A sample is taken
//! when somebody asks, so nothing runs while no page is open.

use crate::util;
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use sysinfo::{Disks, System, MINIMUM_CPU_UPDATE_INTERVAL};

/// Everybody who asks within this time gets the same sample.
const SHARED_FOR: Duration = Duration::from_secs(2);
/// CPU use is measured since the reading before; an older one says too little about now.
const CPU_READING_LASTS: Duration = Duration::from_secs(10);
const GPU_LIMIT: Duration = Duration::from_secs(2);
const MIB: u64 = 1024 * 1024;

static SHARED: Mutex<Option<Sampler>> = Mutex::new(None);

/// `{host, cpu: {percent}, memory: {used, total}, disk: {used, total}, gpus: [{percent, used,
/// total}]}`, sizes in bytes; at most two seconds old.
pub fn read(hub: &Path) -> Value {
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    shared
        .get_or_insert_with(|| Sampler::new(nvidia_programs()))
        .read(hub, Instant::now())
}

/// On `PATH` first; WSL has it in a folder of its own.
fn nvidia_programs() -> Vec<PathBuf> {
    ["nvidia-smi", "/usr/lib/wsl/lib/nvidia-smi"]
        .map(PathBuf::from)
        .to_vec()
}

struct Sample {
    hub: PathBuf,
    at: Instant,
    value: Value,
}

struct Sampler {
    system: Option<System>,
    cpu_read_at: Option<Instant>,
    nvidia: Vec<PathBuf>,
    last: Option<Sample>,
}

impl Sampler {
    fn new(nvidia: Vec<PathBuf>) -> Sampler {
        Sampler {
            system: System::new().ok(),
            cpu_read_at: None,
            nvidia,
            last: None,
        }
    }

    fn read(&mut self, hub: &Path, now: Instant) -> Value {
        let fresh = |s: &&Sample| s.hub == hub && now.duration_since(s.at) < SHARED_FOR;
        if let Some(sample) = self.last.as_ref().filter(fresh) {
            return sample.value.clone();
        }
        let value = json!({
            "host": System::host_name().ok(),
            "cpu": self.cpu(now),
            "memory": self.system.as_mut().and_then(memory),
            "disk": disk(hub),
            "gpus": gpus(&self.nvidia, GPU_LIMIT),
        });
        self.last = Some(Sample {
            hub: hub.to_owned(),
            at: now,
            value: value.clone(),
        });
        value
    }

    fn cpu(&mut self, now: Instant) -> Option<Value> {
        let system = self.system.as_mut()?;
        let recent = |at: Instant| now.duration_since(at) < CPU_READING_LASTS;
        if !self.cpu_read_at.is_some_and(recent) {
            system.refresh_cpu_usage();
            std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        }
        system.refresh_cpu_usage();
        self.cpu_read_at = Some(now);
        let percent = system.global_cpu_usage();
        (!system.cpus().is_empty() && percent.is_finite())
            .then(|| json!({"percent": percent.round() as u64}))
    }
}

fn memory(system: &mut System) -> Option<Value> {
    system.refresh_memory();
    let limit = system
        .cgroup_limits()
        .map(|c| (c.total_memory.saturating_sub(c.free_memory), c.total_memory));
    memory_within((system.used_memory(), system.total_memory()), limit)
}

/// `(used, total)` of the machine, or of the container when that has a lower limit.
fn memory_within(machine: (u64, u64), container: Option<(u64, u64)>) -> Option<Value> {
    let (used, total) = container
        .filter(|(_, limit)| *limit > 0 && *limit < machine.1)
        .unwrap_or(machine);
    size(used, total)
}

fn size(used: u64, total: u64) -> Option<Value> {
    (total > 0).then(|| json!({"used": used, "total": total}))
}

/// The disk that holds `hub`: of the mounts above it the nearest one. Space that only the system
/// may use counts as used.
fn disk(hub: &Path) -> Option<Value> {
    let hub = util::git_path(&hub.canonicalize().ok()?);
    let disks = Disks::new_with_refreshed_list().ok()?;
    let above = disks.iter().filter(|d| hub.starts_with(d.mount_point()));
    let nearest = above.max_by_key(|d| d.mount_point().components().count())?;
    let total = nearest.total_space();
    size(total.saturating_sub(nearest.available_space()), total)
}

/// The GPUs as the first of `programs` that exists tells them within `limit`.
fn gpus(programs: &[PathBuf], limit: Duration) -> Option<Value> {
    let mut child = programs.iter().find_map(|program| {
        Command::new(program)
            .arg("--query-gpu=utilization.gpu,memory.used,memory.total")
            .arg("--format=csv,noheader,nounits")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()
    })?;
    let mut stdout = child.stdout.take()?;
    let (send, answer) = mpsc::channel();
    // A thread of its own: a child of the program can keep the pipe open after the program is gone.
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = stdout.read_to_string(&mut text);
        let _ = send.send(read.map(|_| text));
    });
    let text = answer.recv_timeout(limit);
    let _ = child.kill();
    let _ = child.wait();
    parse_gpus(&text.ok()?.ok()?)
}

/// One line per GPU: use in percent, used and total memory in MiB.
fn parse_gpus(text: &str) -> Option<Value> {
    let lines = text.lines().filter(|l| !l.trim().is_empty());
    let gpus: Vec<Value> = lines.map(parse_gpu).collect::<Option<_>>()?;
    (!gpus.is_empty()).then_some(Value::Array(gpus))
}

fn parse_gpu(line: &str) -> Option<Value> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    let [percent, used, total] = fields[..] else {
        return None;
    };
    let bytes = |mib: &str| mib.parse::<u64>().ok()?.checked_mul(MIB);
    let percent: u64 = percent.parse().ok()?;
    let mut gpu = size(bytes(used)?, bytes(total)?)?;
    gpu["percent"] = json!(percent);
    Some(gpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_gpus_reads_each_gpu_and_refuses_other_text() {
        let two = parse_gpus("12, 2048, 8188\n0, 0, 16384\n").unwrap();
        assert_eq!(
            two,
            json!([{"used": 2048 * MIB, "total": 8188 * MIB, "percent": 12},
                {"used": 0, "total": 16384 * MIB, "percent": 0}])
        );
        for bad in [
            "",
            "NVIDIA-SMI has failed because it could not reach the driver.",
            "12, 2048",
            "12, 2048, 0",
            "[N/A], 1, 2",
            "12, 2048, 8188\nbroken",
        ] {
            assert_eq!(parse_gpus(bad), None, "{bad}");
        }
    }

    #[test]
    fn memory_within_a_container_uses_its_limit() {
        let of = |container| memory_within((6, 16), container);
        assert_eq!(of(None), Some(json!({"used": 6, "total": 16})));
        assert_eq!(of(Some((1, 4))), Some(json!({"used": 1, "total": 4})));
        assert_eq!(of(Some((0, u64::MAX))), of(None), "no limit is set");
        assert_eq!(memory_within((0, 0), None), None);
    }

    /// AC17, on every OS: without `nvidia-smi` the GPU is not available and the others are, and a
    /// second reader within two seconds gets the same sample.
    #[test]
    fn sample_without_a_gpu_has_the_other_parts_and_is_shared() {
        let hub = std::env::temp_dir();
        let mut sampler = Sampler::new(vec![hub.join("missing-nvidia-smi")]);
        let start = Instant::now();
        let first = sampler.read(&hub, start);
        assert!(first["gpus"].is_null(), "{first}");
        assert!(first["cpu"]["percent"].as_u64() <= Some(100), "{first}");
        for part in ["memory", "disk"] {
            let (used, total) = (&first[part]["used"], &first[part]["total"]);
            assert!(used.as_u64().unwrap() <= total.as_u64().unwrap(), "{first}");
        }
        sampler.last.as_mut().unwrap().value["mark"] = json!(true);
        let within = sampler.read(&hub, start + Duration::from_millis(1_999));
        assert_eq!(within["mark"], true);
        let later = sampler.read(&hub, start + SHARED_FOR);
        assert!(later["mark"].is_null(), "{later}");
    }

    /// AC17: a program that hangs, also through its child, is stopped in time; bad output and a
    /// missing first program do no harm.
    #[cfg(unix)]
    #[test]
    fn gpus_from_programs_that_hang_fail_or_answer() {
        let dir = std::env::temp_dir().join(format!("dtech-aidlc-gpu-{}", util::uniq()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = |name: &str, body: &str| {
            let path = dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(&path, mode).unwrap();
            path
        };
        let start = Instant::now();
        let hangs = program("hangs", "sleep 20");
        assert_eq!(gpus(&[hangs], Duration::from_millis(300)), None);
        assert!(start.elapsed() < Duration::from_secs(3));

        let bad = program("bad", "echo no devices were found; exit 6");
        assert_eq!(gpus(&[bad], GPU_LIMIT), None);

        let works = program("works", "echo '7, 1, 2'");
        let found = gpus(&[dir.join("missing"), works], GPU_LIMIT).unwrap();
        assert_eq!(found[0]["percent"], 7);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
