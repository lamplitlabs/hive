use crate::chat::Chats;
use crate::httpx::{HandlerFn, Request, ResponseWriter};
use crate::server::{LoadHubFn, new_handler, open_browser, serve};
use anyhow::{Result, anyhow};
use hive_cli::flags::FlagSet;
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

pub(crate) static RESTART_POLL: std::sync::LazyLock<Mutex<Duration>> =
    std::sync::LazyLock::new(|| Mutex::new(Duration::from_secs(30)));
/// How long a hub whose binary changed keeps serving while conversations
/// have a turn in flight, before it restarts anyway (the daemon's own
/// window for runs in flight).
pub(crate) static DRAIN_CAP: std::sync::LazyLock<Mutex<Duration>> =
    std::sync::LazyLock::new(|| Mutex::new(Duration::from_secs(30 * 60)));
/// How long the hub waits on its way out for conversations to end their
/// sessions (trajectory written, harness session closed, stopped turns
/// noted); launchd allows 20 s before it kills the process.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(12);
/// How long a foreground hub keeps serving after it answers
/// the service-install request, so the page receives the response before the port moves.
pub(crate) static HANDOVER_DELAY: std::sync::LazyLock<Mutex<Duration>> =
    std::sync::LazyLock::new(|| Mutex::new(Duration::from_millis(300)));

/// SIGTERM and SIGINT cancel the token while the guard lives; dropping it
/// unregisters the handlers again.
#[cfg(unix)]
struct SignalStop {
    handle: signal_hook::iterator::Handle,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(unix)]
impl SignalStop {
    fn notify(cancel: &hive_bus::CancellationToken) -> Result<Self> {
        let mut signals = signal_hook::iterator::Signals::new([
            signal_hook::consts::SIGTERM,
            signal_hook::consts::SIGINT,
        ])?;
        let handle = signals.handle();
        let cancel = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("hub-signals".into())
            .spawn(move || {
                if signals.forever().next().is_some() {
                    cancel.cancel();
                }
            })?;
        Ok(Self {
            handle,
            thread: Some(thread),
        })
    }
}

#[cfg(unix)]
impl Drop for SignalStop {
    fn drop(&mut self) {
        self.handle.close();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// signal-hook has no signal iterator off unix. There the first Ctrl+C sets
/// a flag (signal_hook::flag) and a watcher thread turns it into the cancel;
/// dropping the guard unregisters the handler and stops the watcher. The
/// same shape as hive-evolve's `SignalStop`.
#[cfg(not(unix))]
struct SignalStop {
    id: Option<signal_hook::SigId>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(unix))]
impl SignalStop {
    fn notify(cancel: &hive_bus::CancellationToken) -> Result<Self> {
        let hit = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (cancel, watch_hit, watch_stop) = (cancel.clone(), hit.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("hub-signals".into())
            .spawn(move || {
                while !watch_stop.load(Ordering::Relaxed) {
                    if watch_hit.load(Ordering::Relaxed) {
                        cancel.cancel();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })?;
        // Built before the handler so a failed registration stops the watcher.
        let mut guard = Self {
            id: None,
            stop,
            thread: Some(thread),
        };
        guard.id = Some(signal_hook::flag::register(
            signal_hook::consts::SIGINT,
            hit,
        )?);
        Ok(guard)
    }
}

#[cfg(not(unix))]
impl Drop for SignalStop {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            signal_hook::low_level::unregister(id);
        }
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub(crate) fn watch_binary(
    ctx: &hive_bus::CancellationToken,
    stamp: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
) {
    if stamp.is_empty() {
        return;
    }
    while !ctx.is_cancelled() {
        let poll = *RESTART_POLL.lock().expect("restart poll lock poisoned");
        std::thread::sleep(poll);
        if ctx.is_cancelled() {
            return;
        }
        let now = hive_cli::binary_stamp();
        if !now.is_empty() && now != stamp {
            on_change();
            return;
        }
    }
}

/// Keeps a hub whose binary changed alive while conversations work: a
/// restart now would cut their turns. Returns once none is working, the
/// context is cancelled, or `cap` passes; the line says what it waited
/// for (empty when nothing was working).
pub(crate) fn drain_conversations(
    ctx: &hive_bus::CancellationToken,
    chats: &Chats,
    cap: Duration,
) -> String {
    let started = Instant::now();
    let mut most = 0usize;
    let mut announced = false;
    loop {
        let working = chats
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map_or(0, |m| m.working());
        if working == 0 {
            break;
        }
        most = most.max(working);
        // A signal, or the console's "Restart now": the hub goes with the
        // turns in flight, which carry on under the next hub.
        if ctx.is_cancelled() {
            return format!(
                "waited {} for {most} conversation(s) until told to go now",
                minutes(started.elapsed())
            );
        }
        if !announced {
            announced = true;
            eprintln!(
                "hive changed on disk; {working} conversation(s) are working, the hub restarts when they finish (up to {})",
                minutes(cap)
            );
        }
        if started.elapsed() >= cap {
            return format!(
                "waited {} for {most} conversation(s) and stopped them to restart",
                minutes(started.elapsed())
            );
        }
        let poll = *RESTART_POLL.lock().expect("restart poll lock poisoned");
        std::thread::sleep(poll);
    }
    if most == 0 {
        String::new()
    } else {
        format!(
            "waited {} for {most} conversation(s) to finish",
            minutes(started.elapsed())
        )
    }
}

fn minutes(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m{:02}s", secs / 60, secs % 60)
    }
}
static REGISTER_ONCE: std::sync::Once = std::sync::Once::new();
pub fn register() {
    REGISTER_ONCE.call_once(|| {
        for name in ["hub", "serve"] {
            hive_cli::register(hive_cli::Command {
                name: name.to_string(),
                group: "hub".into(),
                summary: "Serve the local owner console".into(),
                usage: format!("hive {name} [--project SLUG] [--port N] [--no-browser] [--host 127.0.0.1] [--front-port N] [--restart-on-change]"),
                aliases: vec![],
                no_store: false,
                read_only: false,
                raw: false,
                flags: Some(hub_flags),
                run: if name == "hub" { run_hub } else { run_serve },
            });
        }
    })
}

/// What the hub says about the front's relay listener: where it listens and
/// whether the owner opened the console to the front.
pub(crate) fn front_line(address: &str, store: Option<&hive_store::Store>) -> String {
    match store.and_then(|s| s.hub_allow_remote()) {
        Some(origin) => format!(
            "Front relay on http://{address} for {origin} (reads pass unsigned, so the front's own login is what guards them; every write needs a member's passkey)"
        ),
        None => format!(
            "Front relay on http://{address} (closed: hub.allow_remote is empty; every request through it gets 403)"
        ),
    }
}

/// The bind failure as the hub reports it, "listen tcp4 127.0.0.1:8765: bind:
/// address already in use": the errno spelled as libc's strerror, with a
/// lower-case initial and without the "(os error N)" suffix.
fn listen_error(host: &str, port: i64, err: &std::io::Error) -> String {
    let text = err.to_string();
    let text = match text.rfind(" (os error ") {
        Some(i) => &text[..i],
        None => text.as_str(),
    };
    let mut chars = text.chars();
    let reason = match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect::<String>(),
        None => String::new(),
    };
    format!("listen tcp4 {host}:{port}: bind: {reason}")
}

fn hub_flags(fs: &mut FlagSet) {
    fs.int_var("port", 8765, "TCP port (0 chooses a free port)");
    fs.string_var("host", "127.0.0.1", "listen address (127.0.0.1 only)");
    fs.int_var(
        "front-port",
        -1,
        "also listen on 127.0.0.1:N for the relay of a front you run (hub.allow_remote; 0 chooses a free port)",
    );
    fs.bool_var("no-browser", false, "do not open the browser");
    fs.bool_var(
        "restart-on-change",
        false,
        "exit 3 when the hive binary changes on disk (the user service restarts it)",
    );
    fs.string_var("project", "", "project slug for serve");
}

/// Whether this hub is the service's own instance: the units `hive service
/// install` writes start it with `--restart-on-change`, and a hub a person
/// starts by hand does not carry the flag.
fn is_service_hub(fs: &FlagSet) -> bool {
    fs.lookup("restart-on-change").is_some() && fs.get_bool("restart-on-change")
}

/// Whether a `hive hub` that finds no store makes one itself (the store
/// `hive init --store-only` makes) and carries on. It does when a person
/// started it by hand: `terminal` says that standard input and standard
/// output are both terminals, and the hub is not the service's own instance
/// (launchd and systemd start that one without a terminal anyway).
pub fn makes_first_store(fs: &FlagSet, terminal: bool, home: &str) -> bool {
    first_store_allowed(terminal, is_service_hub(fs), Path::new(home))
}

fn first_store_allowed(terminal: bool, service: bool, home: &Path) -> bool {
    terminal && !service && home_can_be_made(home)
}

/// The home is there, or the directory it goes in is. A home on a disk that
/// is not mounted has neither, so it is never made on the disk underneath.
fn home_can_be_made(home: &Path) -> bool {
    if home.is_dir() {
        return true;
    }
    // Something else has the home's name, such as a link to a disk that is
    // not mounted: it stays as it is.
    if home.symlink_metadata().is_ok() {
        return false;
    }
    home.parent().is_some_and(Path::is_dir)
}

fn run_hub(c: &mut hive_cli::Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    run_command("hub", c, fs, args)
}

fn run_serve(c: &mut hive_cli::Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    run_command("serve", c, fs, args)
}

fn run_command(name: &str, c: &mut hive_cli::Context, fs: &FlagSet, args: &[String]) -> Result<()> {
    if !args.is_empty() {
        return Err(hive_cli::errorf(
            2,
            "Unexpected arguments",
            "hub and serve take flags only",
            &format!("hive help {name}"),
        )
        .into());
    }
    let host = fs.get_string("host");
    if host != "127.0.0.1" {
        return Err(hive_cli::errorf(
            2,
            "The hub listens on 127.0.0.1 only",
            "Other machines reach the console through a front you run yourself: set hub.allow_remote to the front's origin and give its relay a loopback port; every write through it is passkey-signed",
            &format!("hive {name} --host 127.0.0.1 --front-port 8766"),
        )
        .into());
    }
    let port = i64::from(fs.get_int("port"));
    if !(0..=65535).contains(&port) {
        return Err(hive_cli::errorf(
            2,
            "Invalid port",
            "The port must be between 0 and 65535",
            &format!("hive {name} --port 8765"),
        )
        .into());
    }
    let front_port = i64::from(fs.get_int("front-port"));
    if !(-1..=65535).contains(&front_port) {
        return Err(hive_cli::errorf(
            2,
            "Invalid front port",
            "The front port must be between 0 and 65535",
            &format!("hive {name} --front-port 8766"),
        )
        .into());
    }

    // ADR-038: a store the console opens has the framework's records before anything reads them.
    let store = c
        .store
        .clone()
        .ok_or_else(|| anyhow!("{name}: store is needed"))?;
    match hive_records::ensure_framework(&store, hive_store::HUMAN_AGENT) {
        Err(err) => writeln!(c.err, "framework records: {err:#}")?,
        Ok(seeded) if !seeded.written.is_empty() => writeln!(
            c.out,
            "seeded {} framework record(s) from {}",
            seeded.written.len(),
            seeded.from
        )?,
        Ok(_) => {}
    }
    let mut h = new_handler(Some(Arc::new(store)), None);
    h.service = is_service_hub(fs);
    if name == "serve" {
        h.project = fs.get_string("project");
        if h.project.is_empty() {
            h.project = c.project.clone();
        }
        if h.project.is_empty() {
            let cwd = std::env::current_dir()?;
            if let Some(s) = &h.store
                && let Some(p) = s.project_for_dir(cwd.to_string_lossy().as_ref())?
            {
                h.project = p.slug;
            }
        }
        if h.project.is_empty() {
            return Err(hive_cli::errorf(
                2,
                "No project selected",
                "This directory is not a registered project",
                "hive serve --project SLUG",
            )
            .into());
        }
        let _ = h.entry(h.project.clone())?;
    }

    let listener = TcpListener::bind((host.as_str(), port as u16)).map_err(|err| {
        hive_cli::errorf(
            1,
            "The hub could not listen",
            &listen_error(&host, port, &err),
            &format!("hive {name} --port 0"),
        )
    })?;
    // ADR-070 rule 5: the front's relay reaches a second loopback listener
    // whose every request is via_front - writes need a member's passkey.
    let front_listener = if front_port >= 0 {
        Some(
            TcpListener::bind((host.as_str(), front_port as u16)).map_err(|err| {
                hive_cli::errorf(
                    1,
                    "The hub could not listen for the front",
                    &listen_error(&host, front_port, &err),
                    &format!("hive {name} --front-port 0"),
                )
            })?,
        )
    } else {
        None
    };
    h.port = i64::from(listener.local_addr()?.port());
    // No session's browser opens the console itself: an agent that could
    // would press its own approval cards. The front's relay port neither.
    hive_browser::guard::close_port(listener.local_addr()?.port());
    if let Some(front) = &front_listener {
        hive_browser::guard::close_port(front.local_addr()?.port());
    }
    let address = format!("http://{}", listener.local_addr()?);
    writeln!(
        c.out,
        "Serving on {address} (127.0.0.1 only; writes: decide, settings, tasks, messages, compute; Ctrl-C to stop)"
    )?;
    // Every open conversation holds a provider connection and one
    // connection or child process per MCP server; at launchd's 256 the hub
    // stops being able to spawn git after a handful. The binary raises the
    // limit at start (hive_cli::limits); this says when that fell short.
    if let Some(front) = &front_listener {
        writeln!(
            c.out,
            "{}",
            front_line(&front.local_addr()?.to_string(), h.store.as_deref())
        )?;
    } else if let Some(origin) = h.store.as_deref().and_then(|s| s.hub_allow_remote()) {
        writeln!(
            c.err,
            "hub.allow_remote is {origin}, but no relay port is open; start the hub with --front-port N for the front"
        )?;
    }
    if let Some(allowed) = hive_cli::limits::open_files_allowed()
        && allowed < hive_cli::limits::OPEN_FILES_SHORT
    {
        writeln!(
            c.err,
            "open files: only {allowed} allowed to this process; conversations will run short of them (raise the hard limit, ulimit -Hn, where the service starts)"
        )?;
    }
    if !fs.get_bool("no-browser")
        && let Err(err) = open_browser(address.clone())
    {
        writeln!(
            c.err,
            "Could not open the browser: {err}; open {address} manually"
        )?;
    }

    let ctx = hive_bus::CancellationToken::new();
    let _stop = SignalStop::notify(&ctx)?;
    // Conversations the last hub left mid-turn go idle with a note before
    // the first request arrives.
    let chats: Chats = h.chats.clone();
    if let Some((_, cut, carried)) = h.open_chats() {
        for id in cut {
            writeln!(
                c.err,
                "conversation {id}: the last hub stopped during its turn; it is idle again with a note"
            )?;
        }
        for id in carried {
            writeln!(
                c.err,
                "conversation {id}: the last hub stopped its turn to restart; it carries on now"
            )?;
        }
    }
    // Board snapshots past the view-cache TTL can never be served again;
    // drop them on a timer so an idle hub does not keep every board it built.
    {
        let views = h.views.clone();
        let ttl = h.org_cache_ttl;
        let evict_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("hub-evict".into())
            .spawn(move || crate::view_cache::evict_loop(&evict_ctx, &views, ttl))?;
    }
    // Conversations nobody has written to for a while let their agents go
    // (chat.idle_release_minutes): the trajectory stays on disk for the next
    // message, the provider and MCP connections and their child processes
    // do not stay open for as long as the hub runs.
    {
        let chats = chats.clone();
        let idle_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("hub-chat-idle".into())
            .spawn(move || crate::chat::idle_release_loop(&idle_ctx, &chats))?;
    }
    // A script an agent left running says "I am done" with `hive chat
    // wake`; the loop turns the bus event into a turn of that conversation.
    // The daemon's `chat.finish` (the conversation's pull request merged)
    // finishes it through the same loop.
    if let Some(store) = h.store.clone() {
        let chats = chats.clone();
        let wake_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("hub-chat-wake".into())
            .spawn(move || crate::chat::wake_loop(&wake_ctx, &store, &chats))?;
    }
    // Whether a newer Hive is out: asked when the console starts and once
    // an hour after that (update.latest_url, Hive's own releases unless
    // off). Nothing is downloaded; the banner says what was found.
    if let Some(store) = h.store.clone() {
        let look_ctx = ctx.clone();
        std::thread::Builder::new()
            .name("hub-update-check".into())
            .spawn(move || crate::running::update_look_loop(&look_ctx, &store))?;
    }
    // The watcher and handover threads only flag what happened; their report
    // lines are written once `serve` returns, the first point at which
    // `c.out`/`c.err` are used again.
    let changed = h.binary_changed.clone();
    let forced = Arc::new(AtomicBool::new(false));
    let drained = Arc::new(Mutex::new(String::new()));
    if fs.get_bool("restart-on-change") {
        let watch_ctx = ctx.clone();
        let cancel = ctx.clone();
        let flag = changed.clone();
        let drained = drained.clone();
        let chats = chats.clone();
        std::thread::spawn(move || {
            watch_binary(
                &watch_ctx,
                hive_cli::binary_stamp(),
                Arc::new(move || {
                    flag.store(true, Ordering::SeqCst);
                    // A restart now would cut the turns in flight: wait
                    // for them (bounded), then go.
                    let cap = *DRAIN_CAP.lock().expect("drain cap lock poisoned");
                    let line = drain_conversations(&cancel, &chats, cap);
                    *drained.lock().expect("drain report lock poisoned") = line;
                    cancel.cancel();
                }),
            )
        });
        // The console's "Restart now": a hub that waits for its
        // conversations goes at once; the turns it stops carry on under
        // the next hub (Manager::carry_on_restarted).
        let changed = changed.clone();
        let forced = forced.clone();
        let cancel = ctx.clone();
        h.restart_now = Some(Arc::new(move || {
            if !changed.load(Ordering::SeqCst) {
                return false;
            }
            forced.store(true, Ordering::SeqCst);
            let cancel = cancel.clone();
            // Let the response reach the page before the listener closes.
            std::thread::spawn(move || {
                std::thread::sleep(*HANDOVER_DELAY.lock().expect("handover delay lock poisoned"));
                cancel.cancel();
            });
            true
        }));
    }
    // ADR-038: the console installed the hub service from this foreground hub;
    // stop serving so the service's hub can bind this port, then load its unit.
    let handover: Arc<Mutex<Option<LoadHubFn>>> = Arc::new(Mutex::new(None));
    {
        let handover = handover.clone();
        let handover_once = Once::new();
        let cancel = ctx.clone();
        h.handover = Some(Arc::new(move |load_hub: LoadHubFn| {
            handover_once.call_once(|| {
                *handover.lock().expect("handover lock poisoned") = Some(load_hub);
                // Let the response reach the page before the listener closes.
                std::thread::sleep(*HANDOVER_DELAY.lock().expect("handover delay lock poisoned"));
                cancel.cancel();
            });
        }));
    }
    let handler: HandlerFn =
        Arc::new(move |w: &mut ResponseWriter, r: &Request| h.serve_http(w, r));
    let front = front_listener.map(|front| {
        let ctx = ctx.clone();
        let handler = handler.clone();
        std::thread::spawn(move || crate::httpx::serve_on(&ctx, front, handler, true))
    });
    // serve owns the listener, so it is closed by the time it returns.
    let served = serve(&ctx, listener, handler);
    if let Some(front) = front {
        // The front's listener goes with the console's.
        ctx.cancel();
        match front.join() {
            Ok(Err(err)) => writeln!(c.err, "front listener: {err:#}")?,
            Err(_) => writeln!(c.err, "front listener: its thread panicked")?,
            Ok(Ok(())) => {}
        }
    }
    // Conversations end their sessions before the process goes: the
    // trajectory on disk, the harness session closed, a stopped turn noted.
    let manager = chats.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(manager) = manager {
        let (working, settled) = manager.shutdown(SHUTDOWN_GRACE);
        if working > 0 || !settled {
            writeln!(
                c.err,
                "stopped {working} working conversation(s) to go down{}",
                if settled {
                    ""
                } else {
                    "; some sessions did not close in time and the next hub closes them"
                }
            )?;
        }
    }
    let load_hub = handover.lock().expect("handover lock poisoned").take();
    if let Some(load_hub) = load_hub {
        writeln!(c.out, "handing over to the hive.hub service")?;
        if let Err(load_err) = load_hub() {
            return Err(hive_cli::errorf(
                1,
                "The hub service did not load",
                &format!("{load_err:#}"),
                "hive service install",
            )
            .into());
        }
        writeln!(
            c.out,
            "the hive.hub service now serves {address}; this hub exits"
        )?;
        return Ok(());
    }
    if changed.load(Ordering::SeqCst) {
        let waited = drained.lock().expect("drain report lock poisoned").clone();
        writeln!(
            c.err,
            "hive changed on disk; {}{}exiting 3 so the service restarts the hub",
            if waited.is_empty() {
                String::new()
            } else {
                format!("{waited}; ")
            },
            if forced.load(Ordering::SeqCst) {
                "asked to restart now; "
            } else {
                ""
            }
        )?;
        return Err(hive_cli::errorf(3, "", "", "").into());
    }
    served
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hub_flag_set(args: &[&str]) -> FlagSet {
        let mut fs = FlagSet::new("hub");
        hub_flags(&mut fs);
        let args: Vec<String> = args.iter().map(|a| (*a).to_string()).collect();
        fs.parse(&args).expect("hub flags");
        fs
    }

    /// A hub with no store makes one only for a person who started it by
    /// hand, and only where the home is, or can be made beside what is
    /// already there.
    #[test]
    fn the_first_store_is_made_only_by_hand_at_a_terminal_in_a_home_that_can_be_made() {
        let dir = tempfile::tempdir().expect("dir");
        let there = dir.path().join("there");
        std::fs::create_dir(&there).expect("home");
        let new = dir.path().join("new");
        let unmounted = dir.path().join("volume").join("hive");

        for home in [&there, &new] {
            assert!(first_store_allowed(true, false, home), "{home:?}");
            assert!(
                !first_store_allowed(false, false, home),
                "no terminal: {home:?}"
            );
            assert!(
                !first_store_allowed(true, true, home),
                "the service's hub: {home:?}"
            );
        }
        assert!(!first_store_allowed(true, false, &unmounted));

        // A name something else holds is never a home to make.
        let file = dir.path().join("file");
        std::fs::write(&file, "x").expect("file");
        assert!(!first_store_allowed(true, false, &file));
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&unmounted, &link).expect("link");
            assert!(
                !first_store_allowed(true, false, &link),
                "a link to nowhere"
            );
            let link = dir.path().join("link-there");
            std::os::unix::fs::symlink(&there, &link).expect("link");
            assert!(first_store_allowed(true, false, &link), "a link to a home");
        }

        // Asking changes nothing on disk.
        assert!(!new.exists() && !unmounted.parent().expect("volume").exists());
    }

    /// The service's own hub is the one started with `--restart-on-change`.
    #[test]
    fn the_services_hub_is_told_from_one_started_by_hand_by_its_flag() {
        let dir = tempfile::tempdir().expect("dir");
        let home = dir.path().to_str().expect("home");
        let by_hand = hub_flag_set(&["--no-browser", "--port", "0"]);
        assert!(!is_service_hub(&by_hand));
        assert!(makes_first_store(&by_hand, true, home));
        assert!(!makes_first_store(&by_hand, false, home));
        let service = hub_flag_set(&["--port", "8765", "--no-browser", "--restart-on-change"]);
        assert!(is_service_hub(&service));
        assert!(!makes_first_store(&service, true, home));
    }
}
