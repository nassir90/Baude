//! `baude-server`: run a Baude server, keep its accounts, or (on a host) pair with one and dial out to it.

use std::{
    io::{self, BufRead, IsTerminal},
    net::SocketAddr,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

use baude_server::{
    dial::{self, DialFile},
    http,
    relay::Relay,
    store::Store,
};

const USAGE: &str = "\
usage:
  baude-server serve [--listen ADDR] [--data DIR] [--web DIR] [--public-url URL]
  baude-server account add|password|remove NAME [--data DIR]
  baude-server account list [--data DIR]
  baude-server pair URL CODE [--name NAME]     (on a host: pair it with the account that made CODE)
  baude-server unpair URL                      (on a host: stop dialling that server)
  baude-server dial [--command PATH]           (on a host: dial out to every server it's paired with)

serve listens on 127.0.0.1:8640 by default: put it behind a TLS proxy or tunnel for other machines.";

struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> Option<String> {
        let at = self.0.iter().position(|arg| arg == name)?;
        self.0.remove(at);
        (at < self.0.len()).then(|| self.0.remove(at))
    }

    fn next(&mut self) -> Option<String> {
        (!self.0.is_empty()).then(|| self.0.remove(0))
    }
}

fn data_dir(args: &mut Args) -> io::Result<PathBuf> {
    use etcetera::BaseStrategy;
    match args.flag("--data") {
        Some(dir) => Ok(dir.into()),
        None => Ok(etcetera::choose_base_strategy()
            .map_err(io::Error::other)?
            .data_dir()
            .join("baude-server")),
    }
}

fn dial_file() -> io::Result<PathBuf> {
    use etcetera::BaseStrategy;
    Ok(etcetera::choose_base_strategy()
        .map_err(io::Error::other)?
        .config_dir()
        .join("baude/dial.json"))
}

fn read_password() -> io::Result<String> {
    if io::stdin().is_terminal() {
        rpassword::prompt_password("Password: ")
    } else {
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }
}

fn hostname() -> String {
    std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|name| name.trim().trim_end_matches(".local").to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Host".into())
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(io::stderr)
        .init();
    let mut args = Args(std::env::args().skip(1).collect());
    let result = match args.next().as_deref() {
        Some("serve") => serve(args).await,
        Some("account") => account(args),
        Some("pair") => pair(args).await,
        Some("unpair") => unpair(args),
        Some("dial") => dial(args).await,
        _ => Err(io::Error::other(USAGE)),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(mut args: Args) -> io::Result<()> {
    let listen: SocketAddr = args
        .flag("--listen")
        .as_deref()
        .unwrap_or("127.0.0.1:8640")
        .parse()
        .map_err(io::Error::other)?;
    let web = args.flag("--web").map(PathBuf::from);
    let public_url = args.flag("--public-url");
    let store = Arc::new(Store::open(&data_dir(&mut args)?)?);
    let relay = Arc::new(Relay::new(store));
    let router = http::router(relay, http::Options { web, public_url });
    let listener = tokio::net::TcpListener::bind(listen).await?;
    eprintln!("Baude server on http://{}", listener.local_addr()?);
    axum::serve(listener, router).await
}

fn account(mut args: Args) -> io::Result<()> {
    let store = Store::open(&data_dir(&mut args)?)?;
    let action = args.next();
    if action.as_deref() == Some("list") {
        for name in store.accounts() {
            println!("{name}");
        }
        return Ok(());
    }
    let name = args.next().ok_or_else(|| io::Error::other(USAGE))?;
    match action.as_deref() {
        Some("add") => store.add_account(&name, &read_password()?),
        Some("password") => store.set_password(&name, &read_password()?),
        Some("remove") => store.remove_account(&name),
        _ => return Err(io::Error::other(USAGE)),
    }
    .map_err(io::Error::other)
}

async fn pair(mut args: Args) -> io::Result<()> {
    let name = args.flag("--name").unwrap_or_else(hostname);
    let (Some(url), Some(code)) = (args.next(), args.next()) else {
        return Err(io::Error::other(USAGE));
    };
    let paired = dial::pair(&url, &code, &name)
        .await
        .map_err(io::Error::other)?;
    let path = dial_file()?;
    let mut file = DialFile::load(&path)?;
    file.servers.retain(|server| server.url != paired.url);
    file.servers.push(paired);
    file.save(&path)?;
    println!("Paired with {url}. Run baude-server dial to connect.");
    Ok(())
}

fn unpair(mut args: Args) -> io::Result<()> {
    let url = args.next().ok_or_else(|| io::Error::other(USAGE))?;
    let path = dial_file()?;
    let mut file = DialFile::load(&path)?;
    file.servers
        .retain(|server| server.url != url.trim_end_matches('/'));
    file.save(&path)
}

async fn dial(mut args: Args) -> io::Result<()> {
    let command = args
        .flag("--command")
        .map_or_else(dial::host_command, PathBuf::from);
    let file = DialFile::load(&dial_file()?)?;
    if file.servers.is_empty() {
        return Err(io::Error::other(
            "this host isn't paired with a server: run baude-server pair",
        ));
    }
    let runs: Vec<_> = file
        .servers
        .into_iter()
        .map(|paired| tokio::spawn(dial::run(paired, command.clone())))
        .collect();
    for run in runs {
        let _ = run.await;
    }
    Ok(())
}
