//! Probes run on the real GameMaker VM runner.
//!
//! The tests build data files with `common/gm_probe.rs` (typed chunks, no game file is
//! modified), run them on game runner executables found next to the data files of the local
//! corpora (`tests/common/mod.rs`), and read what `show_debug_message` wrote to the process's
//! standard output. A runner executable is copied into a work directory; nothing in a game's
//! install directory is written.
//!
//! How a runner is started, found out empirically (see `docs/gamemaker-runner-probes.md`):
//!
//! - A Windows runner takes `-game <path to data file>` (UndertaleModTool starts a runner the
//!   same way, `UndertaleModTool/MainWindow.xaml.cs:484`, :511), so the probe need not sit
//!   beside the executable. It runs under `wine` on an X display; `show_debug_message` writes
//!   to the process's standard output. (`-debugoutput <file>` receives the runner's own log,
//!   not `show_debug_message`.)
//! - The Linux runner appends `-game game.unx` itself and reads `game.unx` from the working
//!   directory. It is a 32-bit executable that needs libraries a NixOS host lacks;
//!   `scripts/prepare-gm-linux-runner.sh` makes a directory it runs from.
//!
//! Environment:
//!
//! - `GM_PROBE_DISPLAY`: an X display for the runner windows, e.g. `:77` from `Xvfb :77`. A
//!   runner cannot start without one (wine has no window driver without it); the ignored tests
//!   print `SKIPPED` and pass when it is not set.
//! - `GM_PROBE_WORK`: a work directory (default: `gm-probes` under the system temp directory).
//! - `GM_PROBE_LINUX_RUNNERS_DIR`: a directory with one subdirectory per Linux runner id, each
//!   made by `scripts/prepare-gm-linux-runner.sh`.
//! - `GM_PROBE_GAMES_DIR`: a directory of installed games (Steam's `steamapps/common`), for the
//!   runners of games that are not corpora.
//! - `GM_PROBE_NO_TRACE`: do not repeat a case that stopped the runner under a trace to read its
//!   dialog (the text is then not recorded).
//! - `GM_PROBE_RUNNERS`: a comma-separated list of runner ids to use (default: all present).
//! - `GM_PROBE_CASES`: only the disputed cases whose id contains this text.
//! - `GM_PROBE_PATIENCE`: a whole number that multiplies every time limit, for a loaded machine
//!   (default 1).
//! - `GM_PROBE_PART=k/n`, `GM_PROBE_PREFIXES_ONLY`, `GM_PROBE_BOOLS_ONLY`: parts of `runner_non_ascii_cases`.
//!
//! `cargo test -p datawin --test gm_runner_probes -- --include-ignored --nocapture`
//! prints one line per case and writes `<work>/results/<runner>.tsv`.

// Only `corpora` is used here; the module's other helpers belong to the corpus tests.
#[allow(dead_code)]
mod common;
#[path = "common/gm_array_probe.rs"]
mod gm_array_probe;
#[path = "common/gm_function_probe.rs"]
mod gm_function_probe;
#[path = "common/gm_probe.rs"]
mod gm_probe;
#[path = "common/gm_value_probe.rs"]
mod gm_value_probe;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use datawin::bytecode::types::DataType;
use datawin::FormatVersion;
use gm_probe::*;

#[derive(Clone, Copy, PartialEq)]
enum Host {
    /// A Windows executable run under `wine`.
    Wine,
    /// The Linux runner prepared by `scripts/prepare-gm-linux-runner.sh`.
    Linux,
}

/// Where a Windows runner's executable is.
enum Game {
    /// Beside the data file of this corpus (manifest directory name).
    Corpus(&'static str),
    /// In this directory of `GM_PROBE_GAMES_DIR`: an installed game that is not a corpus.
    Installed(&'static str),
    /// Nowhere: a Linux runner is taken from `GM_PROBE_LINUX_RUNNERS_DIR`.
    Prepared,
}

struct Runner {
    id: &'static str,
    /// The game directory that holds the executable.
    game: Game,
    exe: &'static str,
    /// Files beside the executable that it needs.
    extra: &'static [&'static str],
    host: Host,
    version: fn() -> FormatVersion,
}

/// The runners, one for each runtime an installed game with VM code ships. The executable of a
/// bytecode 17 game does not print its version, but the link time in its PE header is that of one
/// release: `docs/gamemaker-runner-probes.md` has the table. Games with the same link time have the
/// same code sections, so one of them stands for all.
const RUNNERS: &[Runner] = &[
    Runner {
        id: "bc15-1.0.0.1255",
        game: Game::Corpus("10secninjax"),
        exe: "10SNX.exe",
        extra: &["D3DX9_43.dll"],
        host: Host::Wine,
        version: || version(15, 1, 0, 0, 1255),
    },
    Runner {
        id: "bc16-1.0.0.1539",
        game: Game::Prepared,
        exe: "runner",
        extra: &[],
        host: Host::Linux,
        version: || version(16, 1, 0, 0, 1539),
    },
    Runner {
        id: "bc15-linux-1.0.0.1757",
        game: Game::Prepared,
        exe: "runner",
        extra: &[],
        host: Host::Linux,
        version: || version(15, 1, 0, 0, 1757),
    },
    Runner {
        id: "bc15-linux-1.0.0.1763",
        game: Game::Prepared,
        exe: "runner",
        extra: &[],
        host: Host::Linux,
        version: || version(15, 1, 0, 0, 1763),
    },
    Runner {
        id: "bc17-2023.8",
        game: Game::Corpus("schism"),
        exe: "Schism Experimental.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2023, 8, 0, 0),
    },
    Runner {
        id: "bc17-2024.4",
        game: Game::Corpus("justhitthebutton"),
        exe: "Just Hit The Button.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2024, 4, 0, 0),
    },
    Runner {
        id: "bc17-2024.11",
        game: Game::Corpus("maxmanos"),
        exe: "Max Manos.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2024, 11, 0, 0),
    },
    Runner {
        id: "bc17-2024.13",
        game: Game::Corpus("maxmanos2"),
        exe: "Max Manos 2.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2024, 13, 0, 0),
    },
    Runner {
        id: "bc15-1.0.0.466",
        game: Game::Corpus("bounty"),
        exe: "Bounty.exe",
        extra: &["D3DX9_43.dll"],
        host: Host::Wine,
        version: || version(15, 1, 0, 0, 466),
    },
    Runner {
        id: "bc17-2022.1",
        game: Game::Installed("Underworld Idle"),
        exe: "imp_inf.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2022, 1, 0, 0),
    },
    Runner {
        id: "bc17-2022.11",
        game: Game::Installed("Will You Snail"),
        exe: "Will You Snail.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2022, 11, 0, 0),
    },
    Runner {
        id: "bc17-2024.4.0",
        game: Game::Installed("Finn Dorsets Institute For Livestock Replication"),
        exe: "finndorsets.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2024, 4, 0, 0),
    },
    Runner {
        id: "bc17-2024.14",
        game: Game::Installed("Pachinko Farm"),
        exe: "Pachinko Farm.exe",
        extra: &[],
        host: Host::Wine,
        version: || version(17, 2024, 14, 0, 0),
    },
];

fn work_dir() -> PathBuf {
    std::env::var_os("GM_PROBE_WORK")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("gm-probes"))
}

fn display() -> String {
    std::env::var("GM_PROBE_DISPLAY").expect("GM_PROBE_DISPLAY is checked by `stage_runners`")
}

/// A Windows path for a Unix one, as wine's `Z:` drive has it.
fn windows_path(p: &Path) -> String {
    format!("Z:{}", p.display()).replace('/', "\\")
}

/// Every runner process runs in its own systemd scope with a memory cap, no swap, a task cap and
/// a hard `timeout`; killing the scope kills everything the runner started (wine's server, a
/// `script` or `strace` wrapper's child included). Returns the command to configure and the
/// unit name.
fn scoped(program: &str) -> (Command, String) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let unit = format!(
        "gmprobe-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let mut c = Command::new("systemd-run");
    c.args(["--user", "--scope", "-q", &format!("--unit={unit}")])
        .args([
            "-p",
            "MemoryMax=3G",
            "-p",
            "MemorySwapMax=0",
            "-p",
            "TasksMax=2000",
        ])
        .args(["--", "timeout", "-s", "KILL"])
        .arg((300 * patience()).to_string())
        .arg(program);
    (c, unit)
}

/// Kill everything in the scope `unit`, if it still exists.
fn kill_scope(unit: &str) {
    let _ = Command::new("systemctl")
        .args(["--user", "kill", "-s", "KILL", &format!("{unit}.scope")])
        .stderr(Stdio::null())
        .status();
}

/// Create the wine prefix once. Newer runners (2023.8) stop with "Unable to create temporary
/// directory C:\users\<user>\AppData\Local\Temp\GameMaker.<n>" when the prefix lacks that
/// directory, and wine does not make it.
fn ensure_prefix() {
    let prefix = work_dir().join("prefix");
    if !prefix.join("system.reg").exists() {
        // wine does not create the parent of its prefix.
        std::fs::create_dir_all(&prefix).unwrap();
        let (mut cmd, unit) = scoped("wine");
        let mut child = cmd
            .arg("wineboot")
            .arg("-u")
            .env("WINEPREFIX", &prefix)
            .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
            .env("WINEDEBUG", "-all")
            .env("DISPLAY", display())
            .env_remove("WAYLAND_DISPLAY")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("wine starts");
        let status = child.wait().expect("wineboot ends");
        // `wineboot -u` returns while the processes that fill the registry (the COM classes
        // among them) still run; killing the scope then leaves a prefix without them, and a
        // bytecode 17 runner whose `CoCreateInstance(MMDeviceEnumerator)` fails then spins
        // forever in `Audio_Init` (its one-time initialisation waits for a state nothing sets).
        // Wait for the wine server of the prefix to end.
        let (mut wait, wait_unit) = scoped("wineserver");
        let waited = wait
            .arg("-w")
            .env("WINEPREFIX", &prefix)
            .env("WINEDEBUG", "-all")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("wineserver starts");
        kill_scope(&wait_unit);
        kill_scope(&unit);
        assert!(status.success(), "wineboot: {status}");
        assert!(waited.success(), "wineserver -w: {waited}");
    }
    let registry = std::fs::read_to_string(prefix.join("system.reg")).unwrap_or_default();
    assert!(
        registry.to_ascii_lowercase().contains("bcde0395-e52f-467c-8e3d-c4579291692e"),
        "the wine prefix {} lacks the MMDeviceEnumerator class: it was not fully created; delete it",
        prefix.display()
    );
    let user = std::env::var("USER").expect("USER is not set");
    std::fs::create_dir_all(
        prefix
            .join("drive_c/users")
            .join(user)
            .join("AppData/Local/Temp"),
    )
    .unwrap();
}

/// The runners whose files are present, each staged in the work directory.
struct Staged {
    runner: &'static Runner,
    dir: PathBuf,
}

fn stage_runners(test: &str) -> Vec<Staged> {
    if std::env::var_os("GM_PROBE_DISPLAY").is_none() {
        // A runner cannot start without an X display, and these runs take minutes to hours.
        eprintln!(
            "SKIPPED {test}: GM_PROBE_DISPLAY is not set (an X display for the runner, e.g. `Xvfb :77 &` then `:77`)"
        );
        return Vec::new();
    }
    let only: Option<Vec<String>> = std::env::var("GM_PROBE_RUNNERS")
        .ok()
        .map(|s| s.split(',').map(str::to_owned).collect());
    let corpora = common::corpora();
    ensure_prefix();
    let mut out = Vec::new();
    for r in RUNNERS {
        if only.as_ref().is_some_and(|o| !o.iter().any(|x| x == r.id)) {
            continue;
        }
        let dir = work_dir().join(r.id);
        match r.host {
            Host::Linux => {
                let Some(prepared) = std::env::var_os("GM_PROBE_LINUX_RUNNERS_DIR") else {
                    eprintln!(
                        "SKIPPED {test}: runner {} (GM_PROBE_LINUX_RUNNERS_DIR is not set)",
                        r.id
                    );
                    continue;
                };
                let dir = PathBuf::from(prepared).join(r.id);
                if !dir.join("runner").exists() {
                    eprintln!(
                        "SKIPPED {test}: runner {} (no prepared runner in {})",
                        r.id,
                        dir.display()
                    );
                    continue;
                }
                out.push(Staged { runner: r, dir });
            }
            Host::Wine => {
                let game_dir = match r.game {
                    Game::Corpus(name) => corpora
                        .iter()
                        .find(|c| c.name == name)
                        .and_then(|c| c.path.parent().map(Path::to_path_buf)),
                    Game::Installed(name) => std::env::var_os("GM_PROBE_GAMES_DIR")
                        .map(|games| PathBuf::from(games).join(name)),
                    Game::Prepared => None,
                };
                let Some(game_dir) = game_dir else {
                    eprintln!("SKIPPED {test}: runner {} (no game directory)", r.id);
                    continue;
                };
                let exe = game_dir.join(r.exe);
                if !exe.exists() {
                    eprintln!(
                        "SKIPPED {test}: runner {} (missing {})",
                        r.id,
                        exe.display()
                    );
                    continue;
                }
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::copy(&exe, dir.join("runner.exe")).unwrap();
                for f in r.extra {
                    std::fs::copy(game_dir.join(f), dir.join(f)).unwrap();
                }
                out.push(Staged { runner: r, dir });
            }
        }
    }
    assert!(!out.is_empty(), "no runner was available for {test}");
    out
}

/// How a runner process ended.
#[derive(Debug)]
struct Run {
    /// Everything it wrote to standard output.
    stdout: String,
    /// Its exit code, if it exited by itself.
    code: Option<i32>,
    /// Why it was killed, if it was.
    killed: Option<&'static str>,
    /// With `trace`: the text of the dialog the runner showed, as far as it could be read.
    dialog: Vec<String>,
}

/// A runner that shows a runtime error in a dialog does not exit: it waits for the dialog to
/// be closed. A process is taken to be waiting when its output has not grown for this long
/// after a probe marker was printed, or has not printed anything at all for `START_LIMIT` (a runner that cannot start a game
/// prints nothing or crashes).
const IDLE: Duration = Duration::from_secs(4);
const START_LIMIT: Duration = Duration::from_secs(25);
const TOTAL_LIMIT: Duration = Duration::from_secs(240);

/// The factor on every limit (`GM_PROBE_PATIENCE`, default 1).
fn patience() -> u32 {
    std::env::var("GM_PROBE_PATIENCE").map_or(1, |p| {
        p.parse().expect("GM_PROBE_PATIENCE is a whole number")
    })
}

fn wait_idle(
    child: &mut std::process::Child,
    unit: &str,
    out_path: &Path,
) -> (Option<i32>, Option<&'static str>) {
    let patience = patience();
    let start = Instant::now();
    let mut last_len = 0;
    let mut last_growth = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return (status.code(), None);
        }
        let len = std::fs::metadata(out_path).map_or(0, |m| m.len());
        if len != last_len {
            last_len = len;
            last_growth = Instant::now();
        }
        let started = std::fs::read(out_path)
            .map(|b| b.windows(2).any(|w| w == b"[["))
            .unwrap_or(false);
        let reason = if start.elapsed() > TOTAL_LIMIT * patience {
            Some("no exit in the total time limit")
        } else if started && last_growth.elapsed() > IDLE * patience {
            Some("no further output after the first marker")
        } else if !started && last_growth.elapsed() > START_LIMIT * patience {
            Some("no output at all")
        } else {
            None
        };
        if let Some(reason) = reason {
            kill_scope(unit);
            child.kill().ok();
            child.wait().unwrap();
            return (None, Some(reason));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The text of the X requests that draw a dialog, out of an `strace -s` log of `writev`
/// calls: the runs of printable characters after the text "ERROR in" or "FATAL".
fn strace_dialog_text(log: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in log
        .lines()
        .filter(|l| l.contains("ERROR in") || l.contains("FATAL"))
    {
        let Some(start) = line.find("iov_base=\"") else {
            continue;
        };
        let body = &line[start + 10..];
        let mut run = String::new();
        let mut runs = Vec::new();
        let mut chars = body.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                // A C escape, as strace prints: one to three octal digits, or one character.
                let Some(first) = chars.next() else { break };
                let byte = if first.is_digit(8) {
                    let mut v = first.to_digit(8).unwrap();
                    for _ in 0..2 {
                        match chars.peek().and_then(|d| d.to_digit(8)) {
                            Some(d) => {
                                v = v * 8 + d;
                                chars.next();
                            }
                            None => break,
                        }
                    }
                    v as u8
                } else {
                    match first {
                        '"' | '\\' => first as u8,
                        _ => 0,
                    }
                };
                if (b' '..=b'~').contains(&byte) {
                    run.push(byte as char);
                } else {
                    runs.push(std::mem::take(&mut run));
                }
            } else if c == '"' {
                break;
            } else {
                run.push(c);
            }
        }
        runs.push(run);
        let text: Vec<&str> = runs
            .iter()
            .map(|r| r.trim())
            .filter(|r| r.len() > 2 && !r.chars().all(|c| c == '_' || c == '#'))
            .collect();
        if !text.is_empty() {
            out.push(text.join(" / "));
        }
    }
    out
}

/// The text of the dialog in a wine `+relay` line of `SetDlgItemText`/`MessageBox`.
fn relay_dialog_text(line: &str) -> Option<String> {
    let start = line.find("L\"")? + 2;
    let end = line.rfind('"')?;
    let raw = &line[start..end.max(start)];
    let parts: Vec<&str> = raw
        .split("\\r\\n")
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.chars().all(|c| c == '_' || c == '#'))
        .collect();
    Some(parts.join(" / "))
}

/// Run the probe `bytes` on the runner once. With `trace` the dialog a runtime error shows is
/// read: from wine's `+relay` trace of the dialog's text, or from `strace` of the X requests of
/// the Linux runner.
fn run_once(s: &Staged, bytes: &[u8], trace: bool) -> Run {
    let out_path = work_dir().join(format!("{}.stdout", s.runner.id));
    std::fs::create_dir_all(work_dir()).unwrap();
    let out = std::fs::File::create(&out_path).unwrap();
    let mut dialog = Vec::new();
    let (code, killed) = match s.runner.host {
        Host::Wine => {
            let probe = s.dir.join("probe.win");
            std::fs::write(&probe, bytes).unwrap();
            // A 2023.11 runner takes a null pointer fault right after "Checking if INIFile
            // exists" when there is no `options.ini` beside the data file.
            std::fs::write(s.dir.join("options.ini"), "[Windows]\nSleepMargin=10\n").unwrap();
            let prefix = work_dir().join("prefix");
            let (mut cmd, unit) = scoped("wine");
            cmd.current_dir(&s.dir)
                .arg("runner.exe")
                .arg("-game")
                .arg(windows_path(&probe))
                .env("WINEPREFIX", &prefix)
                .env("WINEDLLOVERRIDES", "mscoree,mshtml=")
                .env("WINEDEBUG", if trace { "+relay" } else { "-all" })
                .env("DISPLAY", display())
                .env_remove("WAYLAND_DISPLAY")
                .stdout(out.try_clone().unwrap())
                .stderr(if trace { Stdio::piped() } else { Stdio::null() });
            let mut child = cmd.spawn().expect("wine starts");
            // The relay trace is hundreds of megabytes; keep the dialog lines only.
            let reader = child.stderr.take().map(|err| {
                std::thread::spawn(move || {
                    use std::io::BufRead;
                    let mut keep = Vec::new();
                    let mut r = std::io::BufReader::new(err);
                    let mut buf = Vec::new();
                    while r.read_until(b'\n', &mut buf).unwrap_or(0) > 0 {
                        let line = String::from_utf8_lossy(&buf);
                        if line.contains("Call user32.SetDlgItemText")
                            || line.contains("Call user32.MessageBox")
                        {
                            keep.push(line.trim_end().to_owned());
                        }
                        buf.clear();
                    }
                    keep
                })
            });
            let (code, killed) = wait_idle(&mut child, &unit, &out_path);
            kill_scope(&unit);
            // Take down the wine server of this prefix, and nothing else's.
            let _ = Command::new("wineserver")
                .arg("-k")
                .env("WINEPREFIX", &prefix)
                .status();
            if let Some(r) = reader {
                dialog = r
                    .join()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|l| relay_dialog_text(l))
                    .collect();
            }
            (code, killed)
        }
        Host::Linux => {
            std::fs::write(s.dir.join("game.unx"), bytes).unwrap();
            let log = work_dir().join(format!("{}.strace", s.runner.id));
            let (mut cmd, unit);
            if trace {
                (cmd, unit) = scoped("strace");
                cmd.args(["-f", "-s", "4000", "-e", "trace=writev", "-o"])
                    .arg(&log)
                    .arg(s.dir.join("runner"));
            } else {
                // The runner's standard output is block-buffered into a file and lost when it
                // is killed; a terminal makes it line-buffered.
                (cmd, unit) = scoped("script");
                cmd.arg("-qfec").arg(s.dir.join("runner")).arg("/dev/null");
            }
            let mut child = cmd
                .current_dir(&s.dir)
                .env("DISPLAY", display())
                .env_remove("WAYLAND_DISPLAY")
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(Stdio::null())
                .spawn()
                .expect("the Linux runner starts");
            let r = wait_idle(&mut child, &unit, &out_path);
            kill_scope(&unit);
            if trace {
                let text =
                    String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();
                dialog = strace_dialog_text(&text);
            }
            r
        }
    };
    let stdout = String::from_utf8_lossy(&std::fs::read(&out_path).unwrap()).into_owned();
    Run {
        stdout,
        code,
        killed,
        dialog,
    }
}

/// What a case printed.
#[derive(Clone, Debug)]
struct Outcome {
    /// The lines between its markers, or after its begin marker if the runner stopped.
    lines: Vec<String>,
    /// The runner stopped inside the case.
    stopped: Option<String>,
}

/// Read the markers of `ids` out of `stdout`: for the first id with no end marker, the
/// outcome is the lines after its begin marker (what an error printed), and the later ids
/// are not in the result.
fn parse(ids: &[String], stdout: &str) -> Vec<Outcome> {
    let lines: Vec<&str> = stdout.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut out = Vec::new();
    let mut at = 0;
    for id in ids {
        let begin = format!("[[{id}]]");
        let end = format!("[[/{id}]]");
        let Some(b) = lines[at..].iter().position(|l| *l == begin).map(|p| p + at) else {
            break;
        };
        match lines[b + 1..]
            .iter()
            .position(|l| *l == end)
            .map(|p| p + b + 1)
        {
            Some(e) => {
                out.push(Outcome {
                    lines: lines[b + 1..e].iter().map(|l| (*l).to_owned()).collect(),
                    stopped: None,
                });
                at = e + 1;
            }
            None => {
                let tail: Vec<String> = lines[b + 1..]
                    .iter()
                    .filter(|l| !l.trim().is_empty())
                    .take(12)
                    .map(|l| (*l).to_owned())
                    .collect();
                out.push(Outcome {
                    lines: Vec::new(),
                    stopped: Some(tail.join(" | ")),
                });
                break;
            }
        }
    }
    out
}

/// How a stopped run ended, for the report.
fn ending(run: &Run) -> String {
    match (run.code, run.killed) {
        (_, Some(why)) => format!("killed: {why}"),
        (Some(code), None) => format!("exited with code {code}"),
        (None, None) => "ended by a signal".to_owned(),
    }
}

/// The report of a case that stopped the runner: what it printed after its begin marker, how
/// the process ended, and the dialog text a repeat run with only that case could read.
fn describe_stop(s: &Staged, case: &Case, printed: &str, run: &Run) -> String {
    if std::env::var_os("GM_PROBE_NO_TRACE").is_some() {
        let printed = if printed.is_empty() {
            String::new()
        } else {
            format!("printed: {printed}; ")
        };
        return format!("{printed}{}; dialog not traced", ending(run));
    }
    let again = run_once(
        s,
        &build((s.runner.version)(), std::slice::from_ref(case)),
        true,
    );
    let mut parts = Vec::new();
    if !printed.is_empty() {
        parts.push(format!("printed: {printed}"));
    }
    parts.push(ending(run));
    if again.dialog.is_empty() {
        parts.push("dialog text not read".to_owned());
    } else {
        parts.push(format!("dialog: {}", again.dialog.join(" || ")));
    }
    parts.join("; ")
}

/// The most cases put in one data file: a case that stops the runner costs building the file of
/// the cases after it.
const BATCH: usize = 1000;

/// Run `cases` on the runner: in one process while it keeps going, and after a case that
/// stops the runner (a runtime error ends the game) or a full [`BATCH`], in a new process from
/// the next case.
fn run_cases(s: &Staged, cases: &[Case]) -> Vec<(Case, Outcome)> {
    let v = (s.runner.version)();
    let mut done = Vec::new();
    let mut rest: Vec<Case> = cases.to_vec();
    while !rest.is_empty() {
        let batch = &rest[..rest.len().min(BATCH)];
        let bytes = build(v, batch);
        let run = run_once(s, &bytes, false);
        let ids: Vec<String> = batch.iter().map(|c| c.id.clone()).collect();
        let mut outcomes = parse(&ids, &run.stdout);
        let finished = outcomes.len();
        let stopped_at = outcomes.last().is_some_and(|o| o.stopped.is_some());
        if stopped_at {
            let o = outcomes.last_mut().unwrap();
            let printed = o.stopped.take().unwrap_or_default();
            eprintln!("{}: stopped at {}", s.runner.id, ids[finished - 1]);
            o.stopped = Some(describe_stop(s, &rest[finished - 1], &printed, &run));
        }
        for (c, o) in rest.iter().zip(outcomes) {
            done.push((c.clone(), o));
        }
        if stopped_at || finished == ids.len() {
            rest.drain(..finished);
        } else {
            // Stopped before the next begin marker: nothing was printed for it.
            let c = rest[finished].clone();
            done.push((
                c.clone(),
                Outcome {
                    lines: Vec::new(),
                    stopped: Some(format!("no output; {}", ending(&run))),
                },
            ));
            rest.drain(..=finished);
        }
    }
    done
}

fn record(name: &str, s: &Staged, rows: &[(Case, Outcome)]) {
    let dir = work_dir().join("results");
    std::fs::create_dir_all(&dir).unwrap();
    let mut tsv = String::new();
    for (c, o) in rows {
        let result = match &o.stopped {
            Some(e) => format!("STOPPED: {e}"),
            None => o.lines.join(" | "),
        };
        let line = format!("{}\t{}\t{}\t{}", s.runner.id, c.id, c.what, result);
        eprintln!("{line}");
        tsv.push_str(&line);
        tsv.push('\n');
    }
    std::fs::write(dir.join(format!("{}.{name}.tsv", s.runner.id)), tsv).unwrap();
}

fn hello() -> Vec<Case> {
    vec![Case {
        id: "hello".into(),
        what: "push.d 42.0, printed".into(),
        code: vec![I::PushD(42.0)],
        result: DataType::Double,
        readback: Readback::None,
    }]
}

/// Every probe builds for every runner version, with no runner.
#[test]
fn probes_build() {
    for r in RUNNERS {
        let v = (r.version)();
        let bytes = build(v, &disputed_cases());
        build(v, &speculation_cases());
        build(v, &non_ascii_cases(Profile::Full));
        build(v, &non_ascii_cases(Profile::Reduced));
        build(v, &non_ascii_cases(Profile::Prefixes));
        build(v, &non_ascii_cases(Profile::Bools));
        build(v, &gm_function_probe::cases());
        build(v, &gm_value_probe::cases());
        build(v, &gm_value_probe::instance_cases(v));
        build(v, &gm_array_probe::cases(v));
        assert!(bytes.len() > 1000);
        push_probe(v, DataType::Float, &[DataType::Int32]);
        push_probe(v, DataType::Bool, &[DataType::Int32]);
    }
}

/// The hello-world check: a constant the probe prints is read back.
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_hello() {
    for s in stage_runners("runner_hello") {
        let rows = run_cases(&s, &hello());
        record("hello", &s, &rows);
        let (_, o) = &rows[0];
        assert_eq!(o.stopped, None, "{}", s.runner.id);
        assert_eq!(
            o.lines.first().map(String::as_str),
            Some("42"),
            "{}",
            s.runner.id
        );
    }
}

/// Every disputed case on every runner.
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_disputed_cases() {
    let mut cases = hello();
    cases.extend(
        disputed_cases().into_iter().filter(|c| {
            std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
        }),
    );
    for s in stage_runners("runner_disputed_cases") {
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("disputed", &s, &rows);
    }
}

/// How many operand bytes the runner reads after a push of type Float or Boolean.
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_push_operand_size() {
    for s in stage_runners("runner_push_operand_size") {
        let v = (s.runner.version)();
        let mut rows = Vec::new();
        let (i, l, d) = (DataType::Int32, DataType::Int64, DataType::Double);
        let pop_sets: [&[DataType]; 4] = [
            &[i, i, i, i, i],
            &[i, l, i, i],
            &[i, i, l, i],
            &[i, d, i, i],
        ];
        for (ty, pops) in [DataType::Float, DataType::Bool]
            .into_iter()
            .flat_map(|ty| pop_sets.iter().map(move |p| (ty, *p)))
        {
            let name = push_probe_id(ty, pops);
            let bytes = push_probe(v, ty, pops);
            let run = run_once(&s, &bytes, false);
            let case = Case {
                id: name.clone(),
                what: format!(
                    "`push.i` word rewritten to data type {ty:?}, followed by {W1:#010x}, `pushi.e 222`; then pops of types {pops:?}"
                ),
                code: Vec::new(),
                result: ty,
                readback: Readback::None,
            };
            let mut outcome = parse(std::slice::from_ref(&name), &run.stdout)
                .pop()
                .unwrap_or(Outcome {
                    lines: Vec::new(),
                    stopped: Some(format!("no output; {}", ending(&run))),
                });
            if let Some(printed) = outcome.stopped.take() {
                let again = run_once(&s, &bytes, true);
                outcome.stopped = Some(format!(
                    "{printed}; {}; dialog: {}",
                    ending(&run),
                    again.dialog.join(" || ")
                ));
            }
            rows.push((case, outcome));
        }
        record("push", &s, &rows);
    }
}

/// Which chunks a runner needs to start a game and run room creation code: each chunk of the
/// probe is left out in turn and the hello probe run.
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_needed_chunks() {
    const ALL: [&[u8; 4]; 30] = [
        b"OPTN", b"LANG", b"EXTN", b"SOND", b"AGRP", b"SPRT", b"BGND", b"PATH", b"SCPT", b"SHDR",
        b"FONT", b"TMLN", b"OBJT", b"FEDS", b"ACRV", b"SEQN", b"TAGS", b"ROOM", b"DAFL", b"EMBI",
        b"PSEM", b"PSYS", b"TPAG", b"TGIN", b"VARI", b"FUNC", b"FEAT", b"TXTR", b"AUDO", b"GEN8",
    ];
    // STRG and CODE are not left out: every string reference and the probe itself need them.
    for s in stage_runners("runner_needed_chunks") {
        let v = (s.runner.version)();
        let program = program_of(v, &hello());
        let full = build_program(v, &program);
        let present: Vec<[u8; 4]> = datawin::reader::ChunkIndex::parse(&full)
            .unwrap()
            .chunks()
            .iter()
            .map(|c| c.magic)
            .collect();
        let mut rows = Vec::new();
        for magic in ALL {
            if !present.contains(magic) {
                continue;
            }
            let name = String::from_utf8_lossy(magic).into_owned();
            let built = std::panic::catch_unwind(|| build_omitting(v, &program, &[*magic]));
            let Ok(bytes) = built else {
                eprintln!("{}: the file without {name} cannot be built", s.runner.id);
                continue;
            };
            let run = run_once(&s, &bytes, false);
            let ok = parse(&["hello".to_owned()], &run.stdout)
                .first()
                .is_some_and(|o| {
                    o.stopped.is_none() && o.lines.first().map(String::as_str) == Some("42")
                });
            let case = Case {
                id: format!("without {name}"),
                what: format!("hello probe without the {name} chunk"),
                code: Vec::new(),
                result: DataType::Double,
                readback: Readback::None,
            };
            let outcome = Outcome {
                lines: vec![if ok {
                    "runs".to_owned()
                } else {
                    format!("fails: {}", ending(&run))
                }],
                stopped: None,
            };
            rows.push((case, outcome));
        }
        record("chunks", &s, &rows);
    }
}

/// The points the translation follows beyond the first probes (`speculation_cases`).
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_speculation_cases() {
    let mut cases = hello();
    cases.extend(
        speculation_cases().into_iter().filter(|c| {
            std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
        }),
    );
    for s in stage_runners("runner_speculation_cases") {
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("speculation", &s, &rows);
    }
}

/// Characters that are not ASCII around valid numbers, converted from String (`non_ascii_cases`).
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_non_ascii_cases() {
    // `GM_PROBE_PART=k/n`: only the cases whose index modulo n is k (run the parts in separate
    // work directories to run them at the same time).
    let part: Option<(usize, usize)> = std::env::var("GM_PROBE_PART").ok().map(|p| {
        let (k, n) = p.split_once('/').expect("GM_PROBE_PART is k/n");
        (k.parse().expect("k"), n.parse().expect("n"))
    });
    for s in stage_runners("runner_non_ascii_cases") {
        let profile = if std::env::var_os("GM_PROBE_BOOLS_ONLY").is_some() {
            Profile::Bools
        } else if std::env::var_os("GM_PROBE_PREFIXES_ONLY").is_some() {
            Profile::Prefixes
        } else if s.runner.id.starts_with("bc17") {
            Profile::Reduced
        } else {
            Profile::Full
        };
        let mut cases = hello();
        cases.extend(
            non_ascii_cases(profile)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| part.is_none_or(|(k, n)| i % n == k))
                .map(|(_, c)| c)
                .filter(|c| {
                    std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
                }),
        );
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("nonascii", &s, &rows);
    }
}

/// Which of `names` the runner has no built-in function for: its executable does not hold the
/// name as a C string or as the end of one (a linker may store a string as the tail of a longer
/// one, so a name that is found can still be missing: its call then stops the runner).
fn missing_functions(s: &Staged, names: &[&'static str]) -> Vec<&'static str> {
    let file = match s.runner.host {
        Host::Wine => "runner.exe",
        Host::Linux => "runner",
    };
    let exe = std::fs::read(s.dir.join(file)).unwrap();
    let mut missing = names.to_vec();
    for c_string in exe.split(|b| *b == 0) {
        missing.retain(|name| !c_string.ends_with(name.as_bytes()));
    }
    missing
}

/// Calls of built-in functions whose arguments and result are numbers and strings
/// (`gm_function_probe::cases`). `GM_PROBE_CASES` takes a list separated by commas here, each the
/// beginning of a case id after `fn.`.
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_function_cases() {
    let only: Option<Vec<String>> = std::env::var("GM_PROBE_CASES")
        .ok()
        .map(|f| f.split(',').map(|n| format!("fn.{n}")).collect());
    let wanted: Vec<Case> = gm_function_probe::cases()
        .into_iter()
        .filter(|c| {
            only.as_ref()
                .is_none_or(|o| o.iter().any(|f| c.id.starts_with(f.as_str())))
        })
        .collect();
    for s in stage_runners("runner_function_cases") {
        let absent = missing_functions(&s, &gm_function_probe::names(&wanted));
        for name in &absent {
            eprintln!("{}: no function {name}", s.runner.id);
        }
        let cases: Vec<Case> = hello()
            .into_iter()
            .chain(
                wanted
                    .iter()
                    .filter(|c| !absent.contains(&gm_function_probe::name_of(c)))
                    .cloned(),
            )
            .collect();
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("functions", &s, &rows);
    }
}

/// Values of a known kind in a Variable (`gm_value_probe::cases`).
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_value_cases() {
    let mut cases = hello();
    cases.extend(
        gm_value_probe::cases().into_iter().filter(|c| {
            std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
        }),
    );
    for s in stage_runners("runner_value_cases") {
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("values", &s, &rows);
    }
}

/// Instances, `with` and compound assignment (`gm_value_probe::instance_cases`).
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_instance_cases() {
    for s in stage_runners("runner_instance_cases") {
        let mut cases = hello();
        cases.extend(
            gm_value_probe::instance_cases((s.runner.version)())
                .into_iter()
                .filter(|c| {
                    std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
                }),
        );
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("instances", &s, &rows);
    }
}

/// Array elements outside the array (`gm_array_probe::cases`).
#[test]
#[ignore = "requires local game files, wine and an X display; see the module comment"]
fn runner_array_cases() {
    for s in stage_runners("runner_array_cases") {
        let mut cases = hello();
        cases.extend(
            gm_array_probe::cases((s.runner.version)())
                .into_iter()
                .filter(|c| {
                    std::env::var("GM_PROBE_CASES").map_or(true, |f| c.id.contains(f.as_str()))
                }),
        );
        let rows = run_cases(&s, &cases);
        assert_eq!(rows.len(), cases.len(), "{}", s.runner.id);
        record("arrays", &s, &rows);
    }
}
