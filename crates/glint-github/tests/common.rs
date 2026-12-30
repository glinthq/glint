//! What the client's tests share: the stand-in's repository and a client signed in to it.

use glint_github::fake::{Server, answers};
use glint_github::{Client, Repo, Token};

pub const TOKEN: &str = "github_pat_standin_0123456789";

/// The repository the stand-in's answers are about.
pub fn repo() -> Repo {
    Repo {
        owner: answers::OWNER.into(),
        name: answers::REPO.into(),
    }
}

/// A client signed in to `server` with [`TOKEN`].
pub fn client(server: &Server) -> Client {
    Client::with_api(server.url(), Token::new(TOKEN).expect("a token"))
}
