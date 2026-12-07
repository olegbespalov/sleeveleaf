use iced::futures::channel::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use zbus::{blocking::Connection, fdo};

const NAME: &str = "io.sleeveleaf.Sleeveleaf";
const PATH: &str = "/io/sleeveleaf/Sleeveleaf";

struct Activation(Mutex<Sender<String>>);

#[zbus::interface(name = "io.sleeveleaf.Sleeveleaf")]
impl Activation {
    fn open_link(&self, uri: String) -> fdo::Result<()> {
        if uri.len() > 1024 {
            return Err(fdo::Error::InvalidArgs("Link too long".into()));
        }
        self.0
            .lock()
            .map_err(|_| fdo::Error::Failed("Window unavailable".into()))?
            .try_send(uri)
            .map_err(|_| fdo::Error::Failed("Window unavailable".into()))
    }
}

/// Keep the returned connection alive for the lifetime of the window.
/// A successfully forwarded launch can exit without opening a second window.
pub(super) fn start(uri: Option<&str>) -> zbus::Result<Option<(Connection, Receiver<String>)>> {
    let (sender, receiver) = mpsc::channel(8);
    let connection = zbus::blocking::connection::Builder::session()?
        .serve_at(PATH, Activation(Mutex::new(sender)))?
        .build()?;
    // zbus's default flags allow a second launcher to replace the first owner.
    match connection.request_name_with_flags(NAME, fdo::RequestNameFlags::DoNotQueue.into()) {
        Ok(_) => Ok(Some((connection, receiver))),
        Err(zbus::Error::NameTaken) => {
            connection.call_method(
                Some(NAME),
                PATH,
                Some(NAME),
                "OpenLink",
                &uri.unwrap_or_default(),
            )?;
            Ok(None)
        }
        Err(error) => Err(error),
    }
}
