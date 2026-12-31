//! Du modèle de Genkano vers l'interface, pour les extensions qui l'utilisent.

use genkano_link as link;
use genkano_model as model;

use crate::interface::{provider, types};

impl From<model::Device> for provider::Offered {
    fn from(device: model::Device) -> Self {
        let thermostat = device.thermostat.map(|limits| {
            let (min, max) = limits.range();
            let modes = limits.modes().iter().copied().map(Into::into).collect();
            provider::Thermostat { min: min.get(), max: max.get(), step: limits.step().get(), modes }
        });
        Self {
            id: device.id.into(),
            name: device.name,
            capabilities: device.capabilities.into_iter().map(Into::into).collect(),
            thermostat,
            actions: device.actions.into_iter().collect(),
        }
    }
}

impl From<link::Call> for provider::Call {
    fn from(link::Call { name, device }: link::Call) -> Self {
        Self { name, device: device.map(Into::into) }
    }
}

impl From<link::Network> for provider::Network {
    fn from(network: link::Network) -> Self {
        let link::Network { open_until_ms, availability, bluetooth, nodes } = network;
        let nodes = nodes.into_iter().map(|node| provider::Node {
            address: node.address,
            name: node.name,
            product: node.product,
            progress: match node.progress {
                link::Progress::Joining => provider::Progress::Joining,
                link::Progress::NeedsCode => provider::Progress::NeedsCode,
                link::Progress::Ready => provider::Progress::Ready,
                link::Progress::Failed => provider::Progress::Failed,
                link::Progress::Unsupported => provider::Progress::Unsupported,
            },
            devices: node.devices.into_iter().map(Into::into).collect(),
            health: provider::Health {
                silent: node.health.silent,
                last_heard_ms: node.health.last_heard_ms,
                battery: node.health.battery.map(model::Percent::get),
                weak_battery: node.health.weak_battery,
                weak_link: node.health.weak_link,
            },
            calls: node.calls.into_iter().map(Into::into).collect(),
        });
        Self { open_until_ms, availability, bluetooth, nodes: nodes.collect() }
    }
}

impl TryFrom<types::Wish> for link::Request {
    type Error = link::RequestError;

    fn try_from(wish: types::Wish) -> Result<Self, link::RequestError> {
        Ok(match wish {
            types::Wish::Add(code) => Self::Add(link::Code::new(&code)?),
            types::Wish::Open(open) => Self::Open(open),
            types::Wish::Pair(types::Pairing { address, code }) => {
                Self::Pair { address, code: code.as_deref().map(link::ShownCode::new).transpose()? }
            }
            types::Wish::Rename(types::Renaming { address, name }) => Self::Rename { address, name },
            types::Wish::Remove(types::Removal { address, force }) => Self::Remove { address, force },
            types::Wish::Link(types::Linking { address, name, device }) => {
                let device = device.map(model::DeviceId::new).transpose();
                Self::Link { address, name, device: device.map_err(|_| link::RequestError::UnknownDevice)? }
            }
        })
    }
}

impl From<link::RequestError> for provider::Failure {
    fn from(error: link::RequestError) -> Self {
        match error {
            link::RequestError::Offline => Self::Offline,
            link::RequestError::UnknownNode => Self::UnknownNode,
            link::RequestError::InvalidName => Self::InvalidName,
            link::RequestError::NameTaken => Self::NameTaken,
            link::RequestError::InvalidCode => Self::InvalidCode,
            link::RequestError::UnknownDevice => Self::UnknownDevice,
            link::RequestError::Refused => Self::Refused,
            link::RequestError::NoAnswer => Self::NoAnswer,
        }
    }
}
