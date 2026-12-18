use crate::config::AppConfig;
use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;
use wait_timeout::ChildExt;

/// Serialize calls into the local adb client. Tauri commands can be invoked
/// concurrently; concurrent adb client calls would fight over the same local
/// adb server and the same wireless transport.
static ADB_LOCK: Mutex<()> = Mutex::new(());

fn adb_bin(_cfg: &AppConfig) -> String {
    // GUI apps launched from Finder do not inherit the shell PATH. Prefer the
    // adb bundled inside the app; fall back to common system locations.
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if cfg!(windows) {
                candidates.push(dir.join("resources/binaries/adb.exe").to_string_lossy().into_owned());
                candidates.push(dir.join("binaries/adb.exe").to_string_lossy().into_owned());
                candidates.push(dir.join("adb.exe").to_string_lossy().into_owned());
            } else {
                candidates.push(dir.join("binaries/adb").to_string_lossy().into_owned());
                candidates.push(dir.join("../Resources/binaries/adb").to_string_lossy().into_owned());
            }
        }
    }
    candidates.push("/opt/homebrew/bin/adb".into());
    candidates.push("/usr/local/bin/adb".into());
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join("Library/Android/sdk/platform-tools/adb")
            .to_string_lossy().into_owned());
    }
    for candidate in candidates {
        if Path::new(&candidate).exists() {
            return candidate;
        }
    }
    if cfg!(windows) { "adb.exe".into() } else { "adb".into() }
}

fn serial(cfg: &AppConfig) -> Result<String, String> {
    let ip = cfg.device.ip.trim();
    if ip.is_empty() {
        return Err("未配置设备，请先在设备管理选择设备".into());
    }
    Ok(format!("{}:{}", ip, cfg.device.adb_port))
}

fn run(args: &[&str], cfg: &AppConfig, secs: u64) -> Result<String, String> {
    let _lock = ADB_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut child = Command::new(adb_bin(cfg))
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("无法执行 adb: {}", e))?;
    let timeout = Duration::from_secs(secs.max(1));
    if child
        .wait_timeout(timeout)
        .map_err(|e| format!("等待 adb 结束失败: {}", e))?
        .is_none()
    {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("adb 命令超时（{} 秒）: adb {}", secs, args.join(" ")));
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("读取 adb 输出失败: {}", e))?;
    if output.status.success() {
        Ok(format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)).trim().to_string())
    } else {
        Err(format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)).trim().to_string())
    }
}

/// Sample TCP reachability several times. A sleeping speaker can expose 5555
/// intermittently with high latency; measured first-handshake latency on the
/// speaker's Wi-Fi was 600ms (ICMP first reply 313ms), so a single 800ms probe
/// was too strict and made 测试连接 fail before adb connect was even tried.
/// Returns how many probes succeeded.
fn reachable_sample(cfg: &AppConfig, attempts: usize) -> usize {
    (0..attempts).filter(|i| {
        if *i > 0 { thread::sleep(Duration::from_millis(450)); }
        reachable(cfg)
    }).count()
}

pub fn connect(cfg: &AppConfig) -> Result<String, String> {
    let s = serial(cfg)?;
    let reachable_count = reachable_sample(cfg, 3);
    let mut connect_out;
    if reachable_count == 0 {
        // TCP sampling is only a gate, never a verdict: the speaker can be
        // waking from Wi-Fi power save. Give the adb client one longer attempt
        // before declaring the port unreachable.
        connect_out = run(&["connect", &s], cfg, 15).unwrap_or_else(|e| e);
        if !connect_out.contains("connected to") {
            return Err(format!(
                "设备 ADB 端口连续 3 次不可达且 adb connect 失败: {}。{}。请确认电脑和音箱在同一网络、音箱已唤醒且无线 ADB 已开启",
                s,
                connect_out.trim()
            ));
        }
    } else {
        let _ = run(&["disconnect", &s], cfg, 5);
        connect_out = run(&["connect", &s], cfg, 15).unwrap_or_else(|e| e);
    }
    let mut state = run(&["-s", &s, "get-state"], cfg, 10).unwrap_or_default();
    if state.trim() != "device" {
        let _ = run(&["reconnect", "offline"], cfg, 5);
        thread::sleep(Duration::from_millis(800));
        connect_out = run(&["connect", &s], cfg, 15).unwrap_or_else(|e| e);
        state = run(&["-s", &s, "get-state"], cfg, 10).unwrap_or_default();
    }
    // The device TCP port can be reachable while the local adb server still
    // holds a stale transport from a previous network. It reports the
    // misleading "No route to host" until the server is restarted. Recover
    // once automatically instead of blaming the network.
    if state.trim() != "device" {
        let _ = run(&["kill-server"], cfg, 5);
        let _ = run(&["start-server"], cfg, 10);
        let _ = run(&["disconnect", &s], cfg, 5);
        connect_out = run(&["connect", &s], cfg, 15).unwrap_or_else(|e| e);
        state = run(&["-s", &s, "get-state"], cfg, 10).unwrap_or_default();
    }
    if state.trim() != "device" {
        let list = run(&["devices", "-l"], cfg, 10).unwrap_or_default();
        let hint = if reachable_count == 0 {
            "TCP 探测连续 3 次不可达，音箱可能仍在休眠；请确认无线 ADB 保持开启"
        } else if reachable_count < 3 {
            "ADB 端口间歇可达，但协议握手未完成；请确认设备无线 ADB 保持开启"
        } else if state.trim() == "offline" || connect_out.contains("failed to connect") {
            "ADB 端口开放但协议握手失败，设备 adbd 可能卡住；请重启音箱或重新开启无线 ADB"
        } else if connect_out.contains("No route to host") {
            "本机 adb server 状态已重置，请再试一次"
        } else {
            "请确认设备无线 ADB 已开启"
        };
        return Err(format!(
            "设备状态异常: {}。adb connect: {}。{}。{}。",
            state.trim(),
            connect_out.trim(),
            list.trim(),
            hint
        ));
    }
    Ok(format!("已连接 {}", s))
}

pub fn devices(cfg: &AppConfig) -> Result<String, String> {
    run(&["devices", "-l"], cfg, 10)
}

/// True when the speaker's ADB port is reachable over the network. Only used
/// by reachable_sample() as a cheap gate before adb connect.
///
/// The probe socket is closed with SO_LINGER=0 so close() sends RST instead of
/// FIN. A plain FIN leaves the adbd side in CLOSE_WAIT; three samples per
/// connect() would otherwise accumulate stale transports on the speaker.
///
/// The 2s timeout matters: on this speaker's Wi-Fi the first TCP handshake
/// after wake measured ~600ms. 800ms made all three samples fail while the
/// port was in fact open (nc -G 2 succeeded, adb get-state returned device).
pub fn reachable(cfg: &AppConfig) -> bool {
    let ip = cfg.device.ip.trim();
    if ip.is_empty() { return false; }
    let addr = match format!("{}:{}", ip, cfg.device.adb_port).to_socket_addrs() {
        Ok(mut a) => match a.next() { Some(addr) => addr, None => return false },
        Err(_) => return false,
    };
    match TcpStream::connect_timeout(&addr, Duration::from_millis(2000)) {
        Ok(stream) => {
            // SO_LINGER with 0 timeout makes close() send RST instead of FIN.
            // std's set_linger is still unstable, so use setsockopt directly.
            #[cfg(unix)]
            {
                use std::os::fd::AsRawFd;
                let linger = libc::linger { l_onoff: 1, l_linger: 0 };
                unsafe {
                    libc::setsockopt(
                        stream.as_raw_fd(),
                        libc::SOL_SOCKET,
                        libc::SO_LINGER,
                        &linger as *const _ as *const libc::c_void,
                        std::mem::size_of::<libc::linger>() as libc::socklen_t,
                    );
                }
            }
            true // stream drops here -> RST, no CLOSE_WAIT on adbd
        }
        Err(_) => false,
    }
}

/// Drop the wireless ADB transport for the configured speaker. Every command
/// calls connect() at its start; pairing this with disconnect() at the end
/// keeps the transport short-lived so a PC network switch cannot strand a
/// half-open session on adbd.
pub fn disconnect(cfg: &AppConfig) -> Result<String, String> {
    let ip = cfg.device.ip.trim();
    if ip.is_empty() { return Ok("未配置设备，无需断开".into()); }
    let s = format!("{}:{}", ip, cfg.device.adb_port);
    run(&["disconnect", &s], cfg, 5)
}

/// The speaker's serial number is its WS identity.
pub fn device_sn(cfg: &AppConfig) -> Result<String, String> {
    connect(cfg)?;
    let sn = run(&["-s", &serial(cfg)?, "shell", "getprop", "ro.serialno"], cfg, 15)?;
    let sn = sn.trim().to_string();
    if sn.is_empty() {
        return Err("设备未返回 ro.serialno".into());
    }
    Ok(sn)
}

pub fn install(cfg: &AppConfig, apk: &str) -> Result<String, String> {
    if !apk.to_lowercase().ends_with(".apk") {
        return Err("请选择应用文件".into());
    }
    if !std::path::Path::new(apk).exists() {
        return Err("应用文件不存在".into());
    }
    connect(cfg)?;
    let serial = serial(cfg)?;
    let out = run(&["-s", &serial, "install", "-r", apk], cfg, 120)?;
    // The firmware exposes the final transcript only in logcat. Granting
    // READ_LOGS is required so the APK can turn it into a WS chat frame.
    let grant = run(&["-s", &serial, "shell", "pm", "grant",
        &cfg.device.package_name, "android.permission.READ_LOGS"], cfg, 15)
        .unwrap_or_else(|e| format!("(READ_LOGS 授权失败: {})", e));
    Ok(format!("{}\n{}", out, grant))
}

pub fn open(cfg: &AppConfig) -> Result<String, String> {
    connect(cfg)?;
    let s = serial(cfg)?;
    let pkg = &cfg.device.package_name;
    if !cfg.device.launch_activity.trim().is_empty() {
        let target = format!("{}/{}", pkg, cfg.device.launch_activity);
        run(&["-s", &s, "shell", "am", "start", "-n", &target], cfg, 30)
    } else {
        run(&["-s", &s, "shell", "monkey", "-p", pkg, "-c", "android.intent.category.LAUNCHER", "1"], cfg, 30)
    }
}

pub fn close(cfg: &AppConfig) -> Result<String, String> {
    connect(cfg)?;
    run(&["-s", &serial(cfg)?, "shell", "am", "force-stop", &cfg.device.package_name], cfg, 15)
}

pub fn bundled_apk() -> Result<String, String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // Bundled macOS app: Contents/MacOS -> Contents/Resources
            candidates.push(dir.join("../Resources/resources/rokid-bridge.apk").to_string_lossy().into_owned());
            // Bundled Windows app: resources directory next to the exe
            candidates.push(dir.join("resources/resources/rokid-bridge.apk").to_string_lossy().into_owned());
            candidates.push(dir.join("resources/rokid-bridge.apk").to_string_lossy().into_owned());
            // Development: src-tauri/target/release -> src-tauri/resources
            candidates.push(dir.join("../../resources/rokid-bridge.apk").to_string_lossy().into_owned());
        }
    }
    for path in candidates {
        if std::path::Path::new(&path).exists() {
            return Ok(path);
        }
    }
    Err("内置应用不存在，请重新打包 PC 应用".into())
}

pub fn uninstall(cfg: &AppConfig) -> Result<String, String> {
    connect(cfg)?;
    run(&["-s", &serial(cfg)?, "uninstall", &cfg.device.package_name], cfg, 60)
}

/// A package installed on the speaker, as reported by `pm list packages`.
#[derive(serde::Serialize)]
pub struct AppPackage {
    pub name: String,
    pub path: String,
    pub is_system: bool,
}

/// List installed packages. `third_party_only` restricts the result to apps
/// the user installed (excludes firmware/system packages), which is what the
/// "三方应用" tab manages.
pub fn list_packages(cfg: &AppConfig, third_party_only: bool) -> Result<Vec<AppPackage>, String> {
    connect(cfg)?;
    let s = serial(cfg)?;
    let mut args = vec!["-s", s.as_str(), "shell", "pm", "list", "packages"];
    if third_party_only { args.push("-3"); }
    args.push("-f");
    let out = run(&args, cfg, 30)?;
    let mut items = Vec::new();
    let system_prefixes = ["com.android.", "android.", "com.google.android."];
    for line in out.lines() {
        let line = line.trim();
        let body = match line.strip_prefix("package:") {
            Some(v) => v.trim(),
            None => continue,
        };
        // -f emits "package:<apk path>=<package name>"
        let (path, name) = match body.rsplit_once('=') {
            Some((p, n)) if !n.trim().is_empty() => (p.trim().to_string(), n.trim().to_string()),
            _ => (String::new(), body.to_string()),
        };
        if name.is_empty() { continue; }
        let is_system = path.starts_with("/system/") || system_prefixes.iter().any(|p| name.starts_with(p));
        items.push(AppPackage { name, path, is_system });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(items)
}

/// Install an arbitrary APK supplied by the user (not the bundled bridge app).
/// Unlike `install`, this does not force-grant READ_LOGS to the bridge package.
pub fn install_third_party(cfg: &AppConfig, apk: &str) -> Result<String, String> {
    if !apk.to_lowercase().ends_with(".apk") {
        return Err("请选择 .apk 文件".into());
    }
    if !std::path::Path::new(apk).exists() {
        return Err("应用文件不存在".into());
    }
    connect(cfg)?;
    let serial = serial(cfg)?;
    run(&["-s", &serial, "install", "-r", apk], cfg, 180)
}

/// Uninstall an arbitrary package by name.
pub fn uninstall_package(cfg: &AppConfig, package: &str) -> Result<String, String> {
    let package = package.trim();
    if package.is_empty() {
        return Err("包名不能为空".into());
    }
    connect(cfg)?;
    run(&["-s", &serial(cfg)?, "uninstall", package], cfg, 60)
}

/// Find a component worth starting from `dumpsys package`.
///
/// This firmware's monkey is a no-op: it prints only "** SYS_KEYS has no
/// physical keys..." and exits 0 without injecting anything, so an explicit
/// `am start -n <pkg>/<activity>` is the only reliable way to launch an app.
/// Prefer the MAIN/LAUNCHER activity; firmware apps often declare only a
/// custom action with category DEFAULT, so fall back to their first activity.
fn launcher_activity(cfg: &AppConfig, s: &str, package: &str) -> Result<String, String> {
    let out = run(&["-s", s, "shell", "dumpsys", "package", package], cfg, 30)?;
    let mut fallback: Option<String> = None;
    let mut candidate: Option<String> = None;
    let mut in_activities = false;
    for line in out.lines() {
        let line = line.trim();
        if line.starts_with("Activity Resolver Table:") {
            in_activities = true;
            continue;
        }
        if in_activities && (line.starts_with("Service Resolver Table:")
            || line.starts_with("Receiver Resolver Table:")
            || line.starts_with("Key Set Manager:")) {
            break;
        }
        if !in_activities { continue; }
        // "41cf05e8 cn.rokid.bridge/.MainActivity filter 41ce6560"
        if let Some(pos) = line.find(" filter ") {
            let component = line[..pos].split_whitespace().last().unwrap_or("");
            candidate = match component.split_once('/') {
                Some((pkg, act)) if pkg == package && !act.is_empty() => {
                    if fallback.is_none() { fallback = Some(component.to_string()); }
                    Some(component.to_string())
                }
                _ => None,
            };
            continue;
        }
        if line.contains("Category: \"android.intent.category.LAUNCHER\"") {
            if let Some(component) = candidate.take() {
                return Ok(component);
            }
        }
    }
    fallback.ok_or_else(|| format!("未找到 {} 的可启动界面", package))
}

/// Launch an arbitrary installed package by its resolved activity.
pub fn open_package(cfg: &AppConfig, package: &str) -> Result<String, String> {
    let package = package.trim();
    if package.is_empty() {
        return Err("包名不能为空".into());
    }
    connect(cfg)?;
    let s = serial(cfg)?;
    let component = launcher_activity(cfg, &s, package)?;
    let out = run(&["-s", &s, "shell", "am", "start", "-n", &component], cfg, 30)?;
    if out.lines().any(|line| line.trim().starts_with("Error")) {
        return Err(out);
    }
    Ok(out)
}

/// Force-stop an arbitrary installed package (the "关闭" action of 三方应用).
pub fn close_package(cfg: &AppConfig, package: &str) -> Result<String, String> {
    let package = package.trim();
    if package.is_empty() {
        return Err("包名不能为空".into());
    }
    connect(cfg)?;
    run(&["-s", &serial(cfg)?, "shell", "am", "force-stop", package], cfg, 15)
}

/// Which local IPv4 address the speaker should use to reach this Mac.
fn local_ip(cfg: &AppConfig) -> Result<String, String> {
    let ip = cfg.device.ip.trim();
    if ip.is_empty() {
        return Err("未配置设备，请先在设备管理选择设备".into());
    }
    let target = format!("{}:{}", ip, cfg.device.adb_port);
    let probe = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    probe.connect(target).map_err(|e| e.to_string())?;
    Ok(probe.local_addr().map_err(|e| e.to_string())?.ip().to_string())
}

/// Provision the APK over the same short-lived adb-forward channel used by the
/// old Mac installer, but hand it a WebSocket endpoint instead of an HTTP one.
pub fn pair_ws<F: Fn(&str)>(cfg: &AppConfig, progress: F) -> Result<String, String> {
    let step = |text: &str| progress(text);
    if cfg.ws.device_sn.trim().is_empty() {
        step("[错误] 设备 SN 为空，请先连接音箱");
        return Err("未能获取设备 SN".into());
    }
    step("[1/6] 校验并连接音箱 ADB...");
    connect(cfg)?;
    let serial = serial(cfg)?;
    step(&format!("      设备串行号 {}", serial));
    let package = cfg.device.package_name.trim();
    if package.is_empty() {
        step("[错误] 应用包名为空");
        return Err("请先填写应用包名".into());
    }
    match run(&["-s", serial.as_str(), "shell", "pm", "path", package], cfg, 10) {
        Ok(path) if !path.trim().is_empty() => {
            step(&format!("      已安装应用: {}", path.lines().next().unwrap_or("").trim()));
        }
        _ => {
            step("[错误] 设备上未找到应用，请先安装新版应用");
            return Err("设备上未找到应用，请先安装新版应用".into());
        }
    }

    let session = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    let abstract_name = format!("localabstract:rokid.setup.{}", session);
    step(&format!("[2/6] 建立临时 ADB 转发 session={}", session));
    let forward = match run(&["-s", serial.as_str(), "forward", "tcp:0", abstract_name.as_str()], cfg, 10) {
        Ok(value) => value,
        Err(err) => {
            step(&format!("[错误] ADB forward 失败: {}", err));
            return Err(err);
        }
    };
    let port: u16 = match forward.trim().parse() {
        Ok(value) => value,
        Err(_) => {
            step(&format!("[错误] 无法解析转发端口: {}", forward.trim()));
            return Err(format!("无法解析 adb forward 端口: {}", forward.trim()));
        }
    };
    step(&format!("      本地转发端口 {}", port));

    let result = (|| -> Result<String, String> {
        step("[3/6] 计算 PC 局域网地址...");
        let host = if cfg.ws.host.trim().is_empty() || cfg.ws.host.trim() == "0.0.0.0" {
            let ip = local_ip(cfg)?;
            step(&format!("      自动取得本机 IP {}", ip));
            ip
        } else {
            cfg.ws.host.trim().to_string()
        };
        let activity = {
            let value = cfg.device.launch_activity.trim();
            if value.is_empty() || value.starts_with('.') {
                format!("{}/{}", package, if value.is_empty() { ".MainActivity" } else { value })
            } else {
                value.to_string()
            }
        };
        step(&format!("[4/6] 启动应用配对界面 {}", activity));
        match run(&[
            "-s", serial.as_str(), "shell", "am", "start", "-n", activity.as_str(),
            "-a", "cn.rokid.bridge.PAIR", "--es", "session", session.as_str(),
        ], cfg, 15) {
            Ok(output) => step(&format!("      am start: {}", output.replace('\n', " ").trim())),
            Err(err) => {
                step(&format!("[错误] 启动配对界面失败: {}", err));
                return Err(err);
            }
        }

        step(&format!("[5/6] 写入配置 ws://{}:{}/ sn={} backend={}",
            host, cfg.ws.port, cfg.ws.device_sn, cfg.llm.default_backend));
        let payload = format!("{}\n", json!({
            "ws_host": host,
            "ws_port": cfg.ws.port,
            "sn": cfg.ws.device_sn,
            "account": cfg.ws.device_sn,
            "backend": cfg.llm.default_backend,
        }));

        for attempt in 1..=40 {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                if stream.write_all(payload.as_bytes()).is_ok() {
                    let mut answer = [0u8; 32];
                    if let Ok(count) = stream.read(&mut answer) {
                        let text = String::from_utf8_lossy(&answer[..count]);
                        if text.trim_start().starts_with("OK") {
                            step("[6/6] 应用已确认写入");
                            return Ok(format!(
                                "已写入 WS 配置：ws://{}:{}/，设备 SN {}",
                                host, cfg.ws.port, cfg.ws.device_sn
                            ));
                        }
                    }
                }
            }
            if attempt % 5 == 0 {
                step(&format!("      等待应用确认 {}/40 次...", attempt));
            }
            thread::sleep(Duration::from_millis(250));
        }
        step("[错误] 40 次等待后仍未收到应用的 OK 确认");
        step("[提示] 常见原因：设备上仍是旧签名应用；请重新安装新版应用，再写入 WS 配置");
        Err("音箱未确认 WS 配置。请先安装新版应用，再重试写入".into())
    })();

    step(&format!("[清理] 移除 ADB 转发 tcp:{}", port));
    let _ = run(&["-s", serial.as_str(), "forward", "--remove", &format!("tcp:{}", port)], cfg, 10);
    result
}
