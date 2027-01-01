//! Passe du modèle à l'interface des extensions, et retour. Le kit utilise aussi
//! ce fichier, de l'autre côté de l'interface.

use genkano_link as link;
use genkano_model as model;
use genkano_model::OutOfRange;

use crate::interface::{provider, types};

impl From<model::Capability> for types::Capability {
    fn from(capability: model::Capability) -> Self {
        use model::Capability as C;
        match capability {
            C::Power => Self::Power,
            C::Brightness => Self::Brightness,
            C::ColorTemperature => Self::ColorTemperature,
            C::Color => Self::Color,
            C::CoverPosition => Self::CoverPosition,
            C::TargetTemperature => Self::TargetTemperature,
            C::HeatingMode => Self::HeatingMode,
            C::Lock => Self::Lock,
            C::Playing => Self::Playing,
            C::Volume => Self::Volume,
            C::Vacuum => Self::Vacuum,
            C::Heating => Self::Heating,
            C::LockJammed => Self::LockJammed,
            C::Temperature => Self::Temperature,
            C::Humidity => Self::Humidity,
            C::Occupancy => Self::Occupancy,
            C::Contact => Self::Contact,
            C::Smoke => Self::Smoke,
            C::CarbonMonoxide => Self::CarbonMonoxide,
            C::WaterLeak => Self::WaterLeak,
            C::Illuminance => Self::Illuminance,
            C::Consumption => Self::Consumption,
            C::Battery => Self::Battery,
        }
    }
}

impl From<model::HeatingMode> for types::Heating {
    fn from(mode: model::HeatingMode) -> Self {
        match mode {
            model::HeatingMode::Off => Self::Off,
            model::HeatingMode::Auto => Self::Auto,
            model::HeatingMode::Heat => Self::Heat,
        }
    }
}

impl From<types::Heating> for model::HeatingMode {
    fn from(mode: types::Heating) -> Self {
        match mode {
            types::Heating::Off => Self::Off,
            types::Heating::Auto => Self::Auto,
            types::Heating::Heat => Self::Heat,
        }
    }
}

impl From<model::Vacuum> for types::Vacuum {
    fn from(vacuum: model::Vacuum) -> Self {
        match vacuum {
            model::Vacuum::Docked => Self::Docked,
            model::Vacuum::Cleaning => Self::Cleaning,
            model::Vacuum::Paused => Self::Paused,
            model::Vacuum::Returning => Self::Returning,
            model::Vacuum::Stuck => Self::Stuck,
        }
    }
}

impl From<types::Vacuum> for model::Vacuum {
    fn from(vacuum: types::Vacuum) -> Self {
        match vacuum {
            types::Vacuum::Docked => Self::Docked,
            types::Vacuum::Cleaning => Self::Cleaning,
            types::Vacuum::Paused => Self::Paused,
            types::Vacuum::Returning => Self::Returning,
            types::Vacuum::Stuck => Self::Stuck,
        }
    }
}

impl From<model::VacuumOrder> for types::VacuumOrder {
    fn from(order: model::VacuumOrder) -> Self {
        match order {
            model::VacuumOrder::Clean => Self::Clean,
            model::VacuumOrder::Pause => Self::Pause,
            model::VacuumOrder::Dock => Self::Dock,
        }
    }
}

impl From<types::VacuumOrder> for model::VacuumOrder {
    fn from(order: types::VacuumOrder) -> Self {
        match order {
            types::VacuumOrder::Clean => Self::Clean,
            types::VacuumOrder::Pause => Self::Pause,
            types::VacuumOrder::Dock => Self::Dock,
        }
    }
}

impl From<model::Color> for types::Color {
    fn from(color: model::Color) -> Self {
        Self { hue: color.hue.get(), saturation: color.saturation.get() }
    }
}

impl TryFrom<types::Color> for model::Color {
    type Error = OutOfRange;

    fn try_from(types::Color { hue, saturation }: types::Color) -> Result<Self, OutOfRange> {
        Ok(Self { hue: model::Hue::new(hue)?, saturation: model::Percent::new(saturation)? })
    }
}

impl From<model::State> for types::State {
    fn from(state: model::State) -> Self {
        use model::State as S;
        match state {
            S::Power(on) => Self::Power(on),
            S::Brightness(level) => Self::Brightness(level.get()),
            S::ColorTemperature(mired) => Self::ColorTemperature(mired.get()),
            S::Color(color) => Self::Color(color.into()),
            S::CoverPosition(open) => Self::CoverPosition(open.get()),
            S::TargetTemperature(target) => Self::TargetTemperature(target.get()),
            S::HeatingMode(mode) => Self::HeatingMode(mode.into()),
            S::Lock(locked) => Self::Lock(locked),
            S::Playing(playing) => Self::Playing(playing),
            S::Volume(level) => Self::Volume(level.get()),
            S::Vacuum(vacuum) => Self::Vacuum(vacuum.into()),
            S::Heating(heating) => Self::Heating(heating),
            S::LockJammed(jammed) => Self::LockJammed(jammed),
            S::Temperature(temperature) => Self::Temperature(temperature.get()),
            S::Humidity(humidity) => Self::Humidity(humidity.get()),
            S::Occupancy(present) => Self::Occupancy(present),
            S::Contact(open) => Self::Contact(open),
            S::Smoke(smoke) => Self::Smoke(smoke),
            S::CarbonMonoxide(gas) => Self::CarbonMonoxide(gas),
            S::WaterLeak(leak) => Self::WaterLeak(leak),
            S::Illuminance(lux) => Self::Illuminance(lux.get()),
            S::Consumption(watts) => Self::Consumption(watts.get()),
            S::Battery(level) => Self::Battery(level.get()),
        }
    }
}

/// Une valeur hors des bornes est refusée ici, avant toute la maison.
impl TryFrom<types::Command> for model::Command {
    type Error = OutOfRange;

    fn try_from(command: types::Command) -> Result<Self, OutOfRange> {
        use types::Command as C;
        Ok(match command {
            C::SetPower(on) => Self::SetPower(on),
            C::SetBrightness(level) => Self::SetBrightness(model::Percent::new(level)?),
            C::SetColorTemperature(mired) => Self::SetColorTemperature(model::Mired::new(mired)?),
            C::SetColor(color) => Self::SetColor(color.try_into()?),
            C::SetCoverPosition(open) => Self::SetCoverPosition(model::Percent::new(open)?),
            C::SetTargetTemperature(target) => Self::SetTargetTemperature(model::Celsius::new(target)?),
            C::SetHeatingMode(mode) => Self::SetHeatingMode(mode.into()),
            C::SetLock(locked) => Self::SetLock(locked),
            C::SetPlaying(playing) => Self::SetPlaying(playing),
            C::SetVolume(level) => Self::SetVolume(model::Percent::new(level)?),
            C::SetVacuum(order) => Self::SetVacuum(order.into()),
        })
    }
}

impl From<types::Capability> for model::Capability {
    fn from(capability: types::Capability) -> Self {
        use types::Capability as C;
        match capability {
            C::Power => Self::Power,
            C::Brightness => Self::Brightness,
            C::ColorTemperature => Self::ColorTemperature,
            C::Color => Self::Color,
            C::CoverPosition => Self::CoverPosition,
            C::TargetTemperature => Self::TargetTemperature,
            C::HeatingMode => Self::HeatingMode,
            C::Lock => Self::Lock,
            C::Playing => Self::Playing,
            C::Volume => Self::Volume,
            C::Vacuum => Self::Vacuum,
            C::Heating => Self::Heating,
            C::LockJammed => Self::LockJammed,
            C::Temperature => Self::Temperature,
            C::Humidity => Self::Humidity,
            C::Occupancy => Self::Occupancy,
            C::Contact => Self::Contact,
            C::Smoke => Self::Smoke,
            C::CarbonMonoxide => Self::CarbonMonoxide,
            C::WaterLeak => Self::WaterLeak,
            C::Illuminance => Self::Illuminance,
            C::Consumption => Self::Consumption,
            C::Battery => Self::Battery,
        }
    }
}

impl TryFrom<types::State> for model::State {
    type Error = OutOfRange;

    fn try_from(state: types::State) -> Result<Self, OutOfRange> {
        use types::State as S;
        Ok(match state {
            S::Power(on) => Self::Power(on),
            S::Brightness(level) => Self::Brightness(model::Percent::new(level)?),
            S::ColorTemperature(mired) => Self::ColorTemperature(model::Mired::new(mired)?),
            S::Color(color) => Self::Color(color.try_into()?),
            S::CoverPosition(open) => Self::CoverPosition(model::Percent::new(open)?),
            S::TargetTemperature(target) => Self::TargetTemperature(model::Celsius::new(target)?),
            S::HeatingMode(mode) => Self::HeatingMode(mode.into()),
            S::Lock(locked) => Self::Lock(locked),
            S::Playing(playing) => Self::Playing(playing),
            S::Volume(level) => Self::Volume(model::Percent::new(level)?),
            S::Vacuum(vacuum) => Self::Vacuum(vacuum.into()),
            S::Heating(heating) => Self::Heating(heating),
            S::LockJammed(jammed) => Self::LockJammed(jammed),
            S::Temperature(temperature) => Self::Temperature(model::Celsius::new(temperature)?),
            S::Humidity(humidity) => Self::Humidity(model::Percent::new(humidity)?),
            S::Occupancy(present) => Self::Occupancy(present),
            S::Contact(open) => Self::Contact(open),
            S::Smoke(smoke) => Self::Smoke(smoke),
            S::CarbonMonoxide(gas) => Self::CarbonMonoxide(gas),
            S::WaterLeak(leak) => Self::WaterLeak(leak),
            S::Illuminance(lux) => Self::Illuminance(model::Lux::new(lux)?),
            S::Consumption(watts) => Self::Consumption(model::Watts::new(watts)?),
            S::Battery(level) => Self::Battery(model::Percent::new(level)?),
        })
    }
}

impl From<model::Command> for types::Command {
    fn from(command: model::Command) -> Self {
        use model::Command as C;
        match command {
            C::SetPower(on) => Self::SetPower(on),
            C::SetBrightness(level) => Self::SetBrightness(level.get()),
            C::SetColorTemperature(mired) => Self::SetColorTemperature(mired.get()),
            C::SetColor(color) => Self::SetColor(color.into()),
            C::SetCoverPosition(open) => Self::SetCoverPosition(open.get()),
            C::SetTargetTemperature(target) => Self::SetTargetTemperature(target.get()),
            C::SetHeatingMode(mode) => Self::SetHeatingMode(mode.into()),
            C::SetLock(locked) => Self::SetLock(locked),
            C::SetPlaying(playing) => Self::SetPlaying(playing),
            C::SetVolume(level) => Self::SetVolume(level.get()),
            C::SetVacuum(order) => Self::SetVacuum(order.into()),
        }
    }
}

impl From<link::Request> for types::Wish {
    fn from(request: link::Request) -> Self {
        match request {
            link::Request::Open(open) => Self::Open(open),
            link::Request::Add(code) => Self::Add(code.as_str().to_owned()),
            link::Request::Rename { address, name } => Self::Rename(types::Renaming { address, name }),
            link::Request::Remove { address, force } => Self::Remove(types::Removal { address, force }),
            link::Request::Pair { address, code } => {
                Self::Pair(types::Pairing { address, code: code.map(|code| code.as_str().to_owned()) })
            }
            link::Request::Link { address, name, device } => {
                Self::Link(types::Linking { address, name, device: device.map(Into::into) })
            }
        }
    }
}

impl From<provider::Failure> for link::RequestError {
    fn from(failure: provider::Failure) -> Self {
        match failure {
            provider::Failure::Offline => Self::Offline,
            provider::Failure::UnknownNode => Self::UnknownNode,
            provider::Failure::InvalidName => Self::InvalidName,
            provider::Failure::NameTaken => Self::NameTaken,
            provider::Failure::InvalidCode => Self::InvalidCode,
            provider::Failure::UnknownDevice => Self::UnknownDevice,
            provider::Failure::Refused => Self::Refused,
            provider::Failure::NoAnswer => Self::NoAnswer,
        }
    }
}

impl From<provider::Progress> for link::Progress {
    fn from(progress: provider::Progress) -> Self {
        match progress {
            provider::Progress::Joining => Self::Joining,
            provider::Progress::NeedsCode => Self::NeedsCode,
            provider::Progress::Ready => Self::Ready,
            provider::Progress::Failed => Self::Failed,
            provider::Progress::Unsupported => Self::Unsupported,
        }
    }
}
