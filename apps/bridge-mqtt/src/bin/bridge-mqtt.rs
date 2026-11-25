//! Long-running bridge node with a local control socket.
//! Start with nohup; control it with bridge-mqtt-cli.

use std::sync::Arc;
use std::time::Duration;

use bridge_mqtt::{build_cards, control_socket, load_config, run_control_server, runtime_config};
use bridge_mqtt_node::Node;
use clap::Parser;
use uim_frontend_common::DeferredFrontend;

#[derive(Parser)]
#[command(name = "bridge-mqtt", about = "MQTT SIM bridge daemon")]
struct Args {
    #[arg(short, long, default_value = "apps/bridge-mqtt/config.toml")]
    config: String,
    /// Override frontend.auto_bind from the config file (log frontend only).
    #[arg(long)]
    auto: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let args = Args::parse();
    let config = load_config(&args.config)?;
    let socket = control_socket(&config);

    // The HAL callback needs a FrontendHandle, while the frontend needs the
    // NodeControl returned by Node::new; DeferredFrontend breaks that cycle.
    let deferred = DeferredFrontend::new(config.frontend.capabilities.clone());
    let node = Node::new(
        runtime_config(&config, None)?,
        build_cards(&config.cards)?,
        Arc::new(deferred.clone()),
    )?;
    let control = node.control();

    let kind = config.frontend.kind.clone();
    match kind.as_str() {
        "log" => {}
        "aidl" => {
            let cfg = config.frontend.to_uim_config()?;
            uim_frontend_aidl::attach(&deferred, control.clone(), cfg)?;
        }
        "hidl" => {
            let cfg = config.frontend.to_uim_config()?;
            uim_frontend_hidl::attach(&deferred, control.clone(), cfg)?;
        }
        other => return Err(format!("unknown frontend kind: {other}").into()),
    }

    let runner = node.clone();
    tokio::spawn(async move {
        if let Err(err) = runner.run().await {
            eprintln!("node loop failed: {err}");
        }
    });

    eprintln!("bridge daemon started (control socket: {socket})");
    let control_node = node.clone();
    tokio::spawn(async move {
        if let Err(err) = run_control_server(control_node, &socket).await {
            eprintln!("control socket failed: {err}");
        }
    });

    if kind == "log" && (args.auto || config.frontend.auto_bind.unwrap_or(false)) {
        tokio::spawn(async move {
            loop {
                let _ = control.discover(None, None).await;
                tokio::time::sleep(Duration::from_secs(2)).await;
                if node.sessions().await.is_empty() {
                    if let Some(offer) = node.offers().await.into_iter().next() {
                        match control.open_session(&offer.offer_id).await {
                            Ok(session) => println!(
                                "[auto] session {session} card={} via {}",
                                offer.card_id, offer.peer
                            ),
                            Err(err) => eprintln!("[auto] open failed: {err}"),
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    std::future::pending::<()>().await;
    Ok(())
}
