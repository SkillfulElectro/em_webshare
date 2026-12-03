use anyhow::{bail, ensure, Context, Result};
use emwebshare::{
    server,
    share::{Draft, Room, Shared},
};
use std::{
    env,
    ffi::OsString,
    fs::{self, File},
    io::{self, BufRead, IsTerminal},
    net::{Ipv4Addr, SocketAddrV4},
    path::{Path, PathBuf},
};

const HELP: &str = "EMWebShare CLI — share files and chat without a display

Usage: emwebshare-cli [--bind IPv4] [--port PORT] [--http] [--data-dir DIR] [--] [FILE_OR_DIR ...]

Defaults: HTTPS, all IPv4 interfaces, port 8000. Port 0 selects a free port.
Set EMWS_PASSWORD in the environment to require a room password.
Files are copied into a temporary room. Folders are imported recursively.
In a terminal, type help for room commands. Ctrl+C stops the host.";
const COMMANDS: &str = "list | add PATH | save NAME | remove NAME | chat TEXT | history | cert | quit\nPaths and names use the rest of the line, including spaces. Save writes to the current directory without overwriting.";

struct Options {
    bind: Ipv4Addr,
    port: u16,
    https: bool,
    data_dir: Option<PathBuf>,
    paths: Vec<PathBuf>,
}

fn options(mut args: impl Iterator<Item = OsString>) -> Result<Option<Options>> {
    let mut opts = Options {
        bind: Ipv4Addr::UNSPECIFIED,
        port: 8000,
        https: true,
        data_dir: None,
        paths: vec![],
    };
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .with_context(|| format!("Missing value for {}", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(None);
            }
            Some("--version" | "-V") => {
                println!(
                    "EMWebShare CLI {}",
                    option_env!("EMWS_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
                );
                return Ok(None);
            }
            Some("--port") => {
                opts.port = value()?
                    .to_string_lossy()
                    .parse()
                    .context("Expected a port from 0 to 65535")?
            }
            Some("--bind") => {
                opts.bind = value()?
                    .to_string_lossy()
                    .parse()
                    .context("Expected a local IPv4 address")?
            }
            Some("--data-dir") => opts.data_dir = Some(value()?.into()),
            Some("--http") => opts.https = false,
            Some("--") => {
                opts.paths.extend(args.map(PathBuf::from));
                break;
            }
            Some(s) if s.starts_with('-') => bail!("Unknown option: {s}. See --help"),
            _ => opts.paths.push(arg.into()),
        }
    }
    Ok(Some(opts))
}

fn default_dir() -> Result<PathBuf> {
    #[cfg(not(target_os = "android"))]
    {
        Ok(directories::ProjectDirs::from("", "FC", "EMWebShare")
            .context("No home directory; specify --data-dir")?
            .data_local_dir()
            .to_owned())
    }
    #[cfg(target_os = "android")]
    {
        Ok(
            PathBuf::from(env::var_os("HOME").context("No HOME; specify --data-dir")?)
                .join(".emwebshare"),
        )
    }
}

fn add(room: &Shared, path: &Path, private: &Path) -> Result<usize> {
    // Resolve the root before walking, so aliases cannot include the CA key or the staging area.
    let root = path
        .canonicalize()
        .with_context(|| format!("Cannot open {}", path.display()))?;
    ensure!(
        !root.starts_with(private),
        "Cannot share the host data directory"
    );
    let mut count = 0;
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| !e.path().starts_with(private))
    {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let mut file = room.staging()?;
        io::copy(&mut File::open(entry.path())?, file.as_file_mut())?;
        room.publish(&entry.file_name().to_string_lossy(), file)?;
        count += 1;
    }
    Ok(count)
}

fn command(room: &Shared, private: &Path, ca: &str, line: &str) -> Result<bool> {
    let (verb, arg) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    match verb {
        "" => (),
        "help" => println!("{COMMANDS}"),
        "list" => {
            for file in room.snapshot().iter() {
                println!("{}\t{} B", file.name, file.size);
            }
        }
        "history" => {
            for msg in room.history(0).1 {
                println!("{} {:?}: {:?}", msg.time, msg.username, msg.message);
            }
        }
        "add" if !arg.is_empty() => {
            println!("Added {} file(s)", add(room, Path::new(arg), private)?)
        }
        "save" => {
            let file = room.file(arg).context("No such shared file")?;
            ensure!(
                Path::new(arg).file_name() == Some(arg.as_ref()),
                "Expected a filename"
            );
            let mut dest = tempfile::NamedTempFile::new_in(".")?;
            io::copy(&mut file.reopen()?, dest.as_file_mut())?;
            dest.persist_noclobber(arg)?;
            println!("Saved {arg}");
        }
        "remove" => room.remove(arg),
        "chat" => room.post(Draft {
            username: "Host".into(),
            message: arg.into(),
        })?,
        "cert" => println!("{ca}"),
        "quit" | "exit" => return Ok(false),
        _ => bail!("Unknown or incomplete command. {COMMANDS}"),
    }
    Ok(true)
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let Some(opts) = options(env::args_os().skip(1))? else {
        return Ok(());
    };
    let dir = match opts.data_dir {
        Some(dir) => dir,
        None => default_dir()?,
    };
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    let room = Room::new(&dir.join("sessions"))?;
    for path in opts.paths {
        add(&room, &path, &dir)?;
    }
    let password = match env::var("EMWS_PASSWORD") {
        Ok(value) => value,
        Err(env::VarError::NotPresent) => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut running = server::start_on(
        room.clone(),
        dir.clone(),
        SocketAddrV4::new(opts.bind, opts.port),
        opts.https,
        password,
    )
    .await?;
    for url in running.urls {
        println!("{url}");
    }
    if opts.https {
        println!("CA SHA-256: {}", running.ca_fingerprint);
    }
    let (tx, mut input) = tokio::sync::mpsc::channel(8);
    let interactive = io::stdin().is_terminal();
    if interactive {
        println!("{COMMANDS}");
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines().map_while(Result::ok) {
                if tx.blocking_send(line).is_err() {
                    break;
                }
            }
        });
    }
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    loop {
        tokio::select! {
            result = &mut running.task => return Ok(result??),
            result = &mut signal => { result?; break; },
            line = input.recv(), if interactive => {
                let Some(line) = line else { break; };
                match command(&room, &dir, &running.public_ca, &line) {
                    Ok(false) => break, Ok(true) => (), Err(e) => eprintln!("{e:#}"),
                }
            }
        }
    }
    running.handle.shutdown();
    running.task.await??;
    Ok(())
}
