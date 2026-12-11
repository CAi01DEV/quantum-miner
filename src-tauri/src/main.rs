use std::{
    fs, io::{BufRead, BufReader, Read},
    process::{Child, Command, Stdio},
    os::unix::process::CommandExt,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use serde::Serialize;
use tauri::{Manager, State};

const GPU_LIMIT: f64 = 78.0;
const CPU_LIMIT: f64 = 85.0;

#[derive(Clone, Default, Serialize)]
struct Snapshot {
    running: bool,
    status: String,
    hashrate: f64,
    accepted: u64,
    rejected: u64,
    gpu_temp: Option<f64>,
    cpu_temp: Option<f64>,
    elapsed: u64,
    logs: Vec<String>,
}

#[derive(Default)]
struct Inner {
    child: Option<Child>,
    session: u64,
    view: Snapshot,
}

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Inner>>);

fn temperature(name: &str) -> Option<f64> {
    let mut values = Vec::new();
    for entry in fs::read_dir("/sys/class/hwmon").ok()?.flatten() {
        let p = entry.path();
        if fs::read_to_string(p.join("name"))
            .ok().map(|s| s.trim() == name).unwrap_or(false)
        {
            let raw = fs::read_to_string(p.join("temp1_input")).ok()?;
            let value = raw.trim().parse::<f64>().ok()? / 1000.0;
            if !value.is_finite() || !(0.0..=125.0).contains(&value) {
                return None;
            }
            values.push(value);
        }
    }
    if values.len() == 1 { Some(values[0]) } else { None }
}

fn log_line(s: &mut Snapshot, line: String) {
    s.logs.push(line.chars().take(500).collect());
    if s.logs.len() > 200 {
        s.logs.remove(0);
    }
}

fn stop_child(i: &mut Inner, reason: &str) -> Result<(), String> {
    if let Some(mut child) = i.child.take() {
        if let Err(e) = child.kill() {
            if !matches!(child.try_wait(), Ok(Some(_))) {
                i.child = Some(child);
                return Err(format!("Stop failed: {e}"));
            }
        }
        let _ = child.wait();
    }
    i.view.running = false;
    i.view.hashrate = 0.0;
    i.view.status = reason.into();
    log_line(&mut i.view, format!("[SYSTEM] {reason}"));
    Ok(())
}

fn read_output<R: Read + Send + 'static>(
    pipe: R, shared: Shared, session: u64
) {
    thread::spawn(move || {
        for line in BufReader::new(pipe).lines().map_while(Result::ok) {
            let mut i = shared.0.lock().unwrap();
            if i.session != session { break; }

            if line.contains("Share accepted!") {
                i.view.accepted += 1;
            }
            if line.to_lowercase().contains("share rejected") {
                i.view.rejected += 1;
            }

            if i.view.running && line.contains("[MINING]") {
                if let Some(rate) = line.split('|').nth(1) {
                    if let Some(n) = rate.trim().strip_suffix("MH/s") {
                        if let Ok(v) = n.trim().parse::<f64>() {
                            if v.is_finite() && v >= 0.0 {
                                i.view.hashrate = v;
                            }
                        }
                    }
                }
            }

            log_line(&mut i.view, line);
        }
    });
}

#[tauri::command]
fn snapshot(state: State<'_, Shared>) -> Snapshot {
    let mut i = state.inner().0.lock().unwrap();
    i.view.gpu_temp = temperature("amdgpu");
    i.view.cpu_temp = temperature("k10temp");
    i.view.clone()
}

#[tauri::command]
fn start_mining(
    app: tauri::AppHandle,
    state: State<'_, Shared>,
    pool: String,
    address: String,
    consent: bool,
) -> Result<(), String> {
    if !consent {
        return Err("Accept the mining risks before starting.".into());
    }

    let pool = pool.trim().to_owned();
    let address = address.trim().to_owned();

    if !(pool.starts_with("stratum+tcp://")
        || pool.starts_with("stratum+ssl://"))
        || pool.len() > 250
        || !pool.chars().all(|c| c.is_ascii_alphanumeric()
            || "+:/.-".contains(c))
    {
        return Err("Invalid pool URL.".into());
    }

    if !address.starts_with("qbtc1")
        || !(30..=100).contains(&address.len())
        || !address.chars().all(|c| c.is_ascii_lowercase()
            || c.is_ascii_digit())
    {
        return Err("Enter a valid QBTC payout address.".into());
    }

    let shared = state.inner().clone();
    let mut i = shared.0.lock().unwrap();

    if i.child.is_some() {
        return Err("Miner is already running.".into());
    }

    let gpu = temperature("amdgpu").ok_or("GPU sensor unavailable")?;
    let cpu = temperature("k10temp").ok_or("CPU sensor unavailable")?;

    if gpu >= GPU_LIMIT || cpu >= CPU_LIMIT {
        return Err("Temperature too high to start.".into());
    }

    let mut binary = std::env::current_exe()
        .map_err(|e| e.to_string())?.with_file_name("quantum-btc");

    if !binary.is_file() && cfg!(debug_assertions) {
        binary = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("bin/quantum-btc-x86_64-unknown-linux-gnu");
    }

    if !binary.is_file() {
        return Err("Mining engine not found.".into());
    }

    let workdir = app.path().app_local_data_dir()
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(&workdir).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(binary);
    cmd.current_dir(workdir)
        .env("RUSTICL_ENABLE", "radeonsi")
        .env("QBTC_GPU_DEVICES", "0")
        .env("QBTC_CL_BLOCKS", "4")
        .env("QBTC_CL_THREADS", "64")
        .env("QBTC_CUDA_BATCH_SIZE", "1000000")
        .args([
            "--stratum", &pool,
            "--address", &address,
            "--worker", "QuantumMiner",
            "--backend", "gpu",
            "--gpu-api", "opencl"
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Linux: terminate the miner if its parent process dies.
    let parent = std::process::id();
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() as u32 != parent {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "Parent process exited"
                ));
            }
            Ok(())
        });
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    i.session += 1;
    let session = i.session;
    i.child = Some(child);
    i.view = Snapshot {
        running: true,
        status: "Mining running".into(),
        gpu_temp: Some(gpu),
        cpu_temp: Some(cpu),
        ..Default::default()
    };
    drop(i);

    if let Some(p) = stdout {
        read_output(p, shared.clone(), session);
    }
    if let Some(p) = stderr {
        read_output(p, shared.clone(), session);
    }

    thread::spawn(move || {
        let started = Instant::now();

        loop {
            let mut i = shared.0.lock().unwrap();

            if i.session != session || i.child.is_none() {
                break;
            }

            let result = i.child.as_mut().unwrap().try_wait();
            if let Ok(Some(exit)) = result {
                i.child = None;
                i.view.running = false;
                i.view.hashrate = 0.0;
                i.view.status = format!("Miner exited: {exit}");
                break;
            }

            let gpu = temperature("amdgpu");
            let cpu = temperature("k10temp");
            i.view.gpu_temp = gpu;
            i.view.cpu_temp = cpu;
            i.view.elapsed = started.elapsed().as_secs();

            let reason = if result.is_err() {
                Some("Process monitoring failed")
            } else if gpu.is_none() || cpu.is_none() {
                Some("Safety stop: temperature sensor unavailable")
            } else if gpu.unwrap() >= GPU_LIMIT {
                Some("Safety stop: GPU temperature limit")
            } else if cpu.unwrap() >= CPU_LIMIT {
                Some("Safety stop: CPU temperature limit")
                        } else {
                None
            };

            if let Some(reason) = reason {
                if stop_child(&mut i, reason).is_ok() { break; }
            }

            drop(i);
            thread::sleep(Duration::from_millis(500));
        }
    });

    Ok(())
}

#[tauri::command]
fn stop_mining(state: State<'_, Shared>) -> Result<(), String> {
    stop_child(&mut state.inner().0.lock().unwrap(), "Stopped by user")
}

fn main() {
    tauri::Builder::default()
        .manage(Shared::default())
        .invoke_handler(tauri::generate_handler![
            snapshot, start_mining, stop_mining
        ])
        .build(tauri::generate_context!())
        .expect("Unable to initialize Quantum Miner")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::ExitRequested { .. }
                | tauri::RunEvent::Exit)
            {
                let state = app.state::<Shared>();
                let _ = stop_child(
                    &mut state.inner().0.lock().unwrap(),
                    "Application closed"
                );
            }
        });
}
