//! `ServerEvent::StateChanged` on a client's connect and disconnect, so an
//! embedder that persists the state also keeps clients nobody renamed or moved.

use snapcast_client::{ClientCommand, ClientEvent};
use snapcast_server::ServerEvent;
use snapcast_tests::{connect_client_with_id, expect_event, start_server};
use tokio::sync::mpsc;

/// The first `StateChanged` in `events` that `f` accepts, within `timeout_ms`.
async fn expect_state<F>(events: &mut mpsc::Receiver<ServerEvent>, timeout_ms: u64, mut f: F)
where
    F: FnMut(&snapcast_server::state::ServerState) -> bool,
{
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    loop {
        match tokio::time::timeout_at(deadline, events.recv()).await {
            Ok(Some(ServerEvent::StateChanged(state))) if f(&state) => return,
            Ok(Some(_)) => {}
            Ok(None) => panic!("Server event channel closed"),
            Err(_) => panic!("Timed out waiting for StateChanged"),
        }
    }
}

#[tokio::test]
async fn connect_and_disconnect_emit_state_changed() {
    let mut server = start_server().await;
    let client = connect_client_with_id(server.port, "kitchen").await;
    let mut client_events = client.events;
    expect_event(&mut client_events, 2000, |e| {
        matches!(e, ClientEvent::ServerSettings { .. }).then_some(())
    })
    .await;

    // A new client, connected and in a group, without any command.
    expect_state(&mut server.events, 2000, |s| {
        s.clients.get("kitchen").is_some_and(|c| c.connected)
            && s.groups
                .iter()
                .any(|g| g.clients.iter().any(|c| c == "kitchen"))
    })
    .await;

    client.cmd.send(ClientCommand::Stop).await.ok();

    // Disconnected, but still known (with its group), for the next connect.
    expect_state(&mut server.events, 3000, |s| {
        s.clients.get("kitchen").is_some_and(|c| !c.connected)
    })
    .await;
}
