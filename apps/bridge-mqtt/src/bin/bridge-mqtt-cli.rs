//! CLI is only a local control interface to the daemon: no MQTT connection.

use clap::Parser;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

#[derive(Parser)]
#[command(
    name = "bridge-mqtt-cli",
    about = "Local control CLI for bridge-mqtt daemon"
)]
struct Args {
    /// Control socket of the daemon.
    #[arg(short, long, default_value = "/tmp/bridge-mqtt.sock")]
    socket: String,
    /// Run one command and exit. Without this, an interactive prompt is shown.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

async fn request(socket: &str, line: &str) -> Result<String, Box<dyn std::error::Error>> {
    let mut stream = UnixStream::connect(socket).await?;
    stream.write_all(line.as_bytes()).await?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await?;
    Ok(String::from_utf8_lossy(&response).into_owned())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    if !args.command.is_empty() {
        let line = args.command.join(" ");
        print!("{}", request(&args.socket, &line).await?);
        return Ok(());
    }

    println!("commands: cards | discover [card_id|-) [aid|-] | offers | sessions | open <offer_id> | apdu <session> <hex> | ctrl <session> <action> | close <session> | quit");
    let mut stdin = tokio::io::stdin();
    let mut buffer = [0_u8; 4096];
    loop {
        let n = stdin.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        for line in String::from_utf8_lossy(&buffer[..n]).lines() {
            let line = line.trim();
            if line == "quit" {
                return Ok(());
            }
            if line.is_empty() {
                continue;
            }
            match request(&args.socket, line).await {
                Ok(text) => print!("{text}"),
                Err(err) => eprintln!("error: {err}"),
            }
        }
    }
    Ok(())
}
