//! Ouvre la maison à Internet par un tunnel Cloudflare.
//!
//! Tout ce qui comprend Cloudflare est dans `crates/cloudflare`, sans réseau ni
//! WebAssembly : ce fichier le relie à la maison.

use std::time::{SystemTime, UNIX_EPOCH};

use genkano_cloudflare::{Failure, Method, Request, Setup, Step};
use genkano_kit::{Event, Exposure, Extension, Header, extension, log, network, tunnel};

/// La demande en cours. Son jeton disparaît avec elle.
struct Work {
    exposure: u64,
    token: String,
    setup: Setup,
    /// Le numéro de la réponse attendue.
    waiting: u32,
}

#[derive(Default)]
struct Cloudflare(Option<Work>);

extension!(Cloudflare, "manifest.json");

fn send(token: &str, Request { method, url, body }: Request) -> Result<u32, network::Refusal> {
    let method = match method {
        Method::Get => network::Method::Get,
        Method::Post => network::Method::Post,
        Method::Patch => network::Method::Patch,
        Method::Delete => network::Method::Delete,
    };
    let header = |name: &str, value: String| Header { name: name.into(), value };
    let headers =
        vec![header("authorization", format!("Bearer {token}")), header("content-type", "application/json".into())];
    network::fetch(&network::Request { method, url, headers, body: body.into_bytes() })
}

fn refuse(exposure: u64, failure: Failure) {
    let reason = match failure {
        Failure::Denied => tunnel::Failure::Denied,
        Failure::UnknownDomain => tunnel::Failure::UnknownDomain,
        Failure::TooDeep => tunnel::Failure::TooDeep,
        Failure::NameTaken => tunnel::Failure::NameTaken,
        Failure::Refused(why) => {
            log::warning(&format!("Cloudflare a refusé le tunnel : {why}"));
            tunnel::Failure::Refused
        }
    };
    tunnel::failed(exposure, reason);
}

impl Cloudflare {
    /// Fait une étape, et attend sa réponse s'il en faut une.
    fn follow(&mut self, exposure: u64, token: String, setup: Setup, step: Step) {
        match step {
            Step::Ask(request) => match send(&token, request) {
                Ok(waiting) => self.0 = Some(Work { exposure, token, setup, waiting }),
                // Seul le jeton vient d'une personne : l'en-tête qui le porte est mal écrit.
                Err(network::Refusal::Invalid) => refuse(exposure, Failure::Denied),
                Err(_) => tunnel::failed(exposure, tunnel::Failure::Unreachable),
            },
            Step::Done { account, tunnel } => tunnel::opened(exposure, &tunnel::Route { account, tunnel }),
            Step::Failed(failure) => refuse(exposure, failure),
        }
    }
}

impl Extension for Cloudflare {
    fn start() -> Result<Self, String> {
        Ok(Self::default())
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Exposing(Exposure { id, hostname, token, secret }) => {
                let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                let (setup, step) = Setup::new(hostname, secret, since.as_secs().to_string());
                self.follow(id, token, setup, step);
            }
            Event::Answered(answer) => {
                let Some(Work { exposure, token, mut setup, .. }) =
                    self.0.take_if(|work| work.waiting == answer.request)
                else {
                    return;
                };
                match answer.response {
                    Ok(response) => {
                        let step = setup.answer(response.status, &response.body);
                        self.follow(exposure, token, setup, step);
                    }
                    Err(_) => match setup.earlier() {
                        Some(failure) => refuse(exposure, failure),
                        None => tunnel::failed(exposure, tunnel::Failure::Unreachable),
                    },
                }
            }
            _ => {}
        }
    }
}
