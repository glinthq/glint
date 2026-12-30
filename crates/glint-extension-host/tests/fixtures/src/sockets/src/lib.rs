//! A test extension that opens a TCP connection. Its component imports `wasi:sockets`,
//! which Glint does not give, so Glint refuses it when it loads.

use glint_extension_api::Extension;

struct Sockets;

impl Extension for Sockets {
    fn run_command(_id: String, _args: String) -> Result<(), String> {
        std::net::TcpStream::connect("127.0.0.1:9")
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

glint_extension_api::register!(Sockets);
