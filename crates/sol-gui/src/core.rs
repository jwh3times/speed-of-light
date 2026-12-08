//! [`GuiCore`]: the connection, the poll and the latest snapshot.

use crate::connection::{Connector, Unreachable};
use crate::view::{Snapshot, View};
use sol_ipc::framing::Client;
use sol_ipc::{PROTOCOL_VERSION, Request, Response};

/// The GUI's state between polls: the connection, when there is one, and what the window and the
/// tray show. Each [`poll`](Self::poll) asks the service for its `Status`; nothing is streamed.
#[derive(Debug)]
pub struct GuiCore<C: Connector> {
    connector: C,
    connection: Option<Connection<C::Stream>>,
}

#[derive(Debug)]
struct Connection<S> {
    client: Client<S>,
    service_version: String,
}

impl<C: Connector> GuiCore<C> {
    pub fn new(connector: C) -> Self {
        GuiCore { connector, connection: None }
    }

    /// Ask the service for its status, connecting first if needed, and return what to show.
    pub async fn poll(&mut self) -> View {
        match self.request(&Request::Status).await {
            Ok(Response::Status { devices, guard, backends, startup_profile, .. }) => {
                let snapshot = Snapshot { devices, guard, backends, startup_profile };
                // A request that succeeded left its connection open.
                match &self.connection {
                    Some(c) => View::connected(&c.service_version, &snapshot),
                    None => View::unreachable(&Unreachable::Other { detail: "the connection closed".into() }),
                }
            }
            Ok(other) => View::unreachable(&Unreachable::Other { detail: unexpected(&other) }),
            Err(why) => View::unreachable(&why),
        }
    }

    /// Clear a tripped crash guard (`GuardClear`). `Ok` holds the service's confirmation, `Err`
    /// why it didn't happen. The next [`poll`](Self::poll) shows the result.
    pub async fn clear_guard(&mut self) -> Result<String, String> {
        match self.request(&Request::GuardClear).await {
            Ok(Response::Ok { message }) => Ok(message),
            Ok(Response::Error { message }) => Err(message),
            Ok(other) => Err(unexpected(&other)),
            Err(why) => Err(why.title()),
        }
    }

    /// Send one request. A connection that has ended is opened again once, so a service that
    /// stopped or restarted since the last request is reported as it is now.
    async fn request(&mut self, request: &Request) -> Result<Response, Unreachable> {
        if let Some(c) = &mut self.connection {
            match c.client.call(request).await {
                Ok(response) => return Ok(response),
                Err(_) => self.connection = None,
            }
        }
        let mut c = self.connect().await?;
        let response =
            c.client.call(request).await.map_err(|e| Unreachable::Other { detail: e.to_string() })?;
        self.connection = Some(c);
        Ok(response)
    }

    /// Open a connection and shake hands. A service that speaks another protocol version gets
    /// nothing else.
    async fn connect(&self) -> Result<Connection<C::Stream>, Unreachable> {
        let mut client = Client::new(self.connector.connect().await?);
        match client.call(&Request::Hello { protocol: PROTOCOL_VERSION }).await {
            Ok(Response::Hello { protocol, service_version }) if protocol == PROTOCOL_VERSION => {
                Ok(Connection { client, service_version })
            }
            Ok(Response::Hello { protocol, .. }) => {
                Err(Unreachable::ProtocolMismatch { service_said: format!("it speaks protocol {protocol}") })
            }
            // The service refuses a handshake only for the protocol version. Its words are shown
            // as they are: nothing is read out of them.
            Ok(Response::Error { message }) => Err(Unreachable::ProtocolMismatch { service_said: message }),
            Ok(other) => Err(Unreachable::Other { detail: unexpected(&other) }),
            Err(e) => Err(Unreachable::Other { detail: e.to_string() }),
        }
    }
}

fn unexpected(response: &Response) -> String {
    format!("the service sent an unexpected reply: {response:?}")
}
