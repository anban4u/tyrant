mod agents;
mod cli;
mod connect;
mod files;
mod follow;
mod goals;
mod host;
mod library;
mod machine;
mod permit;
mod phone;
mod share;
mod sources;
mod tree;
mod usage;
mod web;
mod worker;
use library::Library;
use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
    thread,
    time::Duration,
};
type Error = Box<dyn std::error::Error + Send + Sync>;
const HELP: &str = "Tyrant · local session dashboard

  tyrant [serve] [--port 4317] [--data-dir DIR] [--workspace DIR] [--read-only]
                [--rex] [--peer SSH_ALIAS] [--no-live] [--max-agents 8]
                [--reserve 10] [--max-hours 6] [--share PORT] [--phone PORT]
  tyrant goal ...    Create, watch and decide goals from a terminal. See: tyrant goal --help
  tyrant claude-usage  Read a Claude status-line event on stdin and store just its limits
  tyrant check       Count local conversations without printing their contents
  tyrant snapshot    Write local session history to stdout for a trusted SSH peer

The listener is IPv4 loopback only. --workspace restricts new sessions to a
directory and its descendants (defaults to the current directory).
--read-only disables agent control. Organization edits remain local.
--rex enables the optional terminal picker. --peer may be repeated.
--no-live disables querying CLI status. The history scan stays active.
--max-agents limits how many goal workers run at the same time (1 to 512).
--reserve keeps that percentage of every account's limit for you (0 to 90).
--max-hours stops an agent that works on one task for longer (1 to 72).
--share opens a second, read-only port on this computer, for example 4318. It shows
others the goals you share with them, once you run: tailscale serve --bg 4318
--phone opens a port for your own devices, for example 4319, with everything that is here,
once you run: tailscale serve --bg --https=8443 4319
Only the Tailscale account that this computer is signed in with gets in.";
fn main() -> Result<(), Error> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("Missing HOME")?);
    let mut dir = home.join(".tyrant");
    let mut workspace = std::env::current_dir()?;
    let mut port: u16 = 4317;
    let mut read_only = false;
    let mut rex = false;
    let mut live = true;
    let mut peers = vec![];
    let mut capacity: usize = 8;
    let mut reserve: u8 = 10;
    let mut hours: u32 = 6;
    let mut own = None;
    let mut share: Option<u16> = None;
    let mut run = PathBuf::new();
    let mut mode = "serve";
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "serve" => (),
            "goal" => cli::main(&dir, args.collect()),
            "snapshot" => mode = "snapshot",
            "claude-usage" => mode = "claude-usage",
            "check" => mode = "check",
            "worker" => mode = "worker",
            // What an agent does, in a terminal.
            "follow" => mode = "follow",
            // For the Tyrant of another computer, over SSH.
            "host" => mode = "host",
            "--run" => run = PathBuf::from(args.next().ok_or("Expected run directory")?),
            "--max-agents" => {
                capacity = args.next().ok_or("Missing agent limit")?.parse()?;
                if !(1..=512).contains(&capacity) {
                    return Err("Use an agent limit from 1 to 512".into());
                }
            }
            "--reserve" => {
                reserve = args.next().ok_or("Missing reserve")?.parse()?;
                if reserve > 90 {
                    return Err("Use a reserve from 0 to 90 percent".into());
                }
            }
            "--max-hours" => {
                hours = args.next().ok_or("Missing hours")?.parse()?;
                if !(1..=72).contains(&hours) {
                    return Err("Use 1 to 72 hours".into());
                }
            }
            "--data-dir" => dir = PathBuf::from(args.next().ok_or("Expected data directory")?),
            "--port" => port = args.next().ok_or("Missing port")?.parse()?,
            "--share" => share = Some(args.next().ok_or("Missing port")?.parse()?),
            "--phone" => own = Some(args.next().ok_or("Missing port")?.parse()?),
            "--workspace" => workspace = PathBuf::from(args.next().ok_or("Expected workspace")?),
            "--read-only" => read_only = true,
            "--rex" => rex = true,
            "--no-live" => live = false,
            "--peer" => {
                let name = args.next().ok_or("Expected SSH alias")?;
                if !connect::is_alias(&name) {
                    return Err("Use a unique SSH alias".into());
                }
                if !peers.contains(&name) {
                    peers.push(name)
                }
            }
            "--help" | "-h" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => return Err(format!("Unknown argument {arg}\n{HELP}").into()),
        }
    }
    if mode == "claude-usage" {
        usage::capture_claude(&dir, std::io::stdin().lock())?;
        return Ok(());
    }
    if mode == "worker" {
        return worker::run(&run);
    }
    if mode == "follow" {
        return Ok(follow::run(run)?);
    }
    if mode == "host" {
        return Ok(host::serve(&dir, &home)?);
    }
    let codex_root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"))
        .join("sessions");
    let profiles = sources::claude_profiles(
        &home,
        std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    );
    let mut scanner = sources::Scanner::new(home.clone(), profiles.clone());
    if mode != "serve" {
        let shared = Arc::new(RwLock::new(Library::default()));
        scanner.scan(&shared);
        let lib = shared.read().unwrap();
        if mode == "snapshot" {
            connect::export(&lib)?
        } else {
            let mut counts = std::collections::BTreeMap::new();
            for s in lib.sessions.values() {
                let i = counts.entry(&s.agent).or_insert((0, 0));
                i.0 += 1;
                i.1 += s.count
            }
            for (agent, (count, messages)) in counts {
                println!("{agent}: {count} sessions, {messages} messages")
            }
            println!("Total: {} sessions", lib.sessions.len());
            for e in &lib.warnings {
                eprintln!("{e}")
            }
        }
        return Ok(());
    }
    let root = workspace.canonicalize()?;
    if !root.is_dir() {
        return Err("Workspace must be a directory".into());
    }
    let mut library = Library::open(&dir)?;
    let lock = std::fs::File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("tyrant.lock"))?;
    lock.try_lock()
        .map_err(|_| "Another Tyrant process is using this data directory")?;
    library.looked = !live;
    for peer in &peers {
        library.peers.insert(peer.clone(), false);
    }
    let shared = Arc::new(RwLock::new(library));
    let mut goals = goals::Store::open(&dir, reserve)?;
    goals.hours = hours;
    let goals = Arc::new(goals);
    let server = Arc::new(tiny_http::Server::http(("127.0.0.1", port))?);
    let host = server
        .server_addr()
        .to_ip()
        .ok_or("Expected local address")?
        .to_string();
    // Others get here, and never to the server above.
    let front = share
        .map(|port| tiny_http::Server::http(("127.0.0.1", port)))
        .transpose()?;
    let share = front
        .as_ref()
        .and_then(|s| Some(s.server_addr().to_ip()?.port()));
    // The human's own devices get here.
    let pocket = own
        .map(|port: u16| tiny_http::Server::http(("127.0.0.1", port)))
        .transpose()?;
    let own = pocket
        .as_ref()
        .and_then(|s| Some(s.server_addr().to_ip()?.port()));
    if !read_only {
        let (hit, hits) = std::sync::mpsc::channel();
        let dispatcher = worker::Dispatcher::new(goals.clone(), &dir, capacity, hit, live);
        thread::spawn(move || dispatcher.work());
        if live {
            let store = goals.clone();
            thread::spawn(move || worker::watch_codex(&store, &hits));
        }
        if live {
            let store = goals.clone();
            let profiles: Vec<_> = profiles.iter().map(|(p, _)| p.clone()).collect();
            thread::spawn(move || worker::watch_sign_ins(&store, &profiles));
        }
        let (store, lib, data) = (goals.clone(), shared.clone(), dir.clone());
        thread::spawn(move || worker::watch_claude(&store, &data, &lib));
    }
    let nonce = agents::random_id()?;
    let app = Arc::new(web::App {
        host: host.clone(),
        root,
        profiles: profiles.iter().map(|(p, _)| p.clone()).collect(),
        read_only,
        rex,
        terminals: Default::default(),
        lib: shared.clone(),
        jobs: Default::default(),
        nonce: nonce.clone(),
        usage: Default::default(),
        data_dir: dir.clone(),
        goals: goals.clone(),
        capacity,
        live,
        recent: Default::default(),
        changes: Default::default(),
        share,
        sharing: Default::default(),
        phone: own,
        phoning: Default::default(),
    });
    cli::announce(&dir, &host, &nonce)?;
    println!("Tyrant is listening at http://{host}/");
    if let (Some(front), Some(port)) = (front, share) {
        println!("Shared goals are at http://127.0.0.1:{port}/ for Tailscale Serve only.");
        let door = Arc::new(share::Door {
            store: goals,
            home,
            port,
        });
        thread::spawn(move || door.serve(&front));
    }
    if let (Some(pocket), Some(port)) = (pocket, own) {
        println!(
            "Your own devices get in at http://127.0.0.1:{port}/ through Tailscale Serve only."
        );
        let app = app.clone();
        thread::spawn(move || Arc::new(phone::Phone::default()).serve(&pocket, port, &app));
    }
    println!("History stays local. Press Ctrl+C to stop.");
    for peer in peers {
        let lib = shared.clone();
        thread::spawn(move || connect::peer(lib, peer));
    }
    if live {
        let l = shared.clone();
        thread::spawn(move || {
            loop {
                let live = connect::open_codex(&codex_root)
                    .into_iter()
                    .chain(connect::claude_status(&profiles))
                    .collect();
                let mut lib = l.write().unwrap();
                (lib.live, lib.looked) = (live, true);
                drop(lib);
                thread::sleep(Duration::from_secs(12))
            }
        });
    }
    let sessions = app.clone();
    thread::spawn(move || {
        let mut back = read_only;
        loop {
            scanner.scan(&shared);
            sessions.reclaim(&mut back);
            thread::sleep(Duration::from_secs(3));
        }
    });
    for _ in 0..5 {
        let srv = server.clone();
        let app = app.clone();
        thread::spawn(move || {
            for req in srv.incoming_requests() {
                app.handle(req)
            }
        });
    }
    for req in server.incoming_requests() {
        app.handle(req)
    }
    Ok(())
}
