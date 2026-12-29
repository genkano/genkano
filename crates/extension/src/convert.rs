//! Passe du modèle à l'interface des extensions, et retour.

use rusty_home_model as model;
use rusty_home_model::OutOfRange;

use crate::runtime::bindings::rusty_home::extension::types;

impl From<model::Capability> for types::Capability {
    fn from(capability: model::Capability) -> Self {
        use model::Capability as C;
        match capability {
            C::Power => Self::Power,
            C::Brightness => Self::Brightness,
            C::ColorTemperature => Self::ColorTemperature,
            C::CoverPosition => Self::CoverPosition,
            C::TargetTemperature => Self::TargetTemperature,
            C::HeatingMode => Self::HeatingMode,
            C::Lock => Self::Lock,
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

impl From<model::State> for types::State {
    fn from(state: model::State) -> Self {
        use model::State as S;
        match state {
            S::Power(on) => Self::Power(on),
            S::Brightness(level) => Self::Brightness(level.get()),
            S::ColorTemperature(mired) => Self::ColorTemperature(mired.get()),
            S::CoverPosition(open) => Self::CoverPosition(open.get()),
            S::TargetTemperature(target) => Self::TargetTemperature(target.get()),
            S::HeatingMode(mode) => Self::HeatingMode(mode.into()),
            S::Lock(locked) => Self::Lock(locked),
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
            C::SetCoverPosition(open) => Self::SetCoverPosition(model::Percent::new(open)?),
            C::SetTargetTemperature(target) => Self::SetTargetTemperature(model::Celsius::new(target)?),
            C::SetHeatingMode(mode) => Self::SetHeatingMode(mode.into()),
            C::SetLock(locked) => Self::SetLock(locked),
        })
    }
}
