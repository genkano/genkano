//! Une extension faite pour une autre version de l'interface.
//!
//! Le moteur n'accepte que des types identiques. Ici, les valeurs passent par leurs
//! noms : une extension plus ancienne ne reçoit pas ce qu'elle ne connaît pas, et
//! continue de marcher sans être compilée de nouveau. C'est plus lent que la
//! liaison directe, qui reste celle des extensions faites pour cette version.
//!
//! L'interface ne fait donc que grandir. Les essais le vérifient avec les versions
//! gardées dans `wit-past`.

use std::pin::Pin;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use wasmtime::component::types::{ComponentFunc, ComponentItem};
use wasmtime::component::{Component, Func, InstancePre, Linker, Type, Val};
use wasmtime::{Engine, Error, Result, Store, bail, format_err};

use crate::catalog::{PACKAGE, readable};
use crate::runtime::Guest;
use crate::runtime::bindings::genkano::extension::{
    account, automation, bluetooth, cards, clock, controls, esphome, history, home, host, live, maps, matter, mqtt,
    network, peers, provider, screens, sockets, tunnel, types,
};

/// Ce que l'hôte copie au plus pour un seul appel : une valeur nommée prend bien
/// plus de place que dans l'extension.
const MAX_COPIED: usize = 16 * 1024 * 1024;

type Now = Box<dyn Fn(&mut Guest, Value) -> Result<Value> + Send + Sync>;
type Answer<'a> = Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>>;
type Later = fn(&mut Guest, Value) -> Answer<'_>;

/// Une fonction de l'hôte, appelée avec la liste de ses arguments.
enum Call {
    Now(Now),
    Later(Later),
}

fn now<A: DeserializeOwned + 'static, R: Serialize + 'static>(call: fn(&mut Guest, A) -> R) -> Call {
    Call::Now(Box::new(move |guest, given| answered(&call(guest, read(given)?))))
}

/// Un argument inconnu vient d'une extension plus récente que cette version.
fn read<A: DeserializeOwned>(given: Value) -> Result<A> {
    serde_json::from_value(given)
        .map_err(|error| format_err!("elle demande ce que cette version de Genkano ne connaît pas ({error})"))
}

fn answered(answer: &impl Serialize) -> Result<Value> {
    serde_json::to_value(answer).map_err(Error::from)
}

/// Toutes les fonctions de `extension.wit`.
fn find(interface: &str, function: &str) -> Option<Call> {
    Some(match (interface, function) {
        ("account", "state") => now(|guest, ()| account::Host::state(guest)),
        ("account", "step") => now(|guest, (sign_in, stage)| account::Host::step(guest, sign_in, stage)),
        ("account", "expired") => now(|guest, ()| account::Host::expired(guest)),
        ("automation", "tell") => now(|guest, (message,)| automation::Host::tell(guest, message)),
        ("automation", "wake-in-ms") => now(|guest, (delay,)| automation::Host::wake_in_ms(guest, delay)),
        ("cards", "show") => now(|guest, (cards,)| cards::Host::show(guest, cards)),
        ("clock", "local") => now(|guest, (at_s, zone)| clock::Host::local(guest, at_s, zone)),
        ("clock", "day-start") => {
            now(|guest, (year, month, day, zone)| clock::Host::day_start(guest, year, month, day, zone))
        }
        ("controls", "offer") => now(|guest, (panels,)| controls::Host::offer(guest, panels)),
        ("controls", "tell") => now(|guest, (readings,)| controls::Host::tell(guest, readings)),
        ("controls", "sent") => {
            now(|guest, (adjustment, expected, within_s)| controls::Host::sent(guest, adjustment, expected, within_s))
        }
        ("controls", "failed") => now(|guest, (adjustment, reason)| controls::Host::failed(guest, adjustment, reason)),
        ("esphome", "send") => now(|guest, (board, kind, payload)| esphome::Host::send(guest, board, kind, payload)),
        ("history", "measures") => Call::Later(|guest, given| {
            Box::pin(async move {
                let (device, capability, start_s, end_s, step_s) = read(given)?;
                answered(&history::Host::measures(guest, device, capability, start_s, end_s, step_s).await)
            })
        }),
        ("history", "energy") => Call::Later(|guest, given| {
            Box::pin(async move {
                let (edges,) = read(given)?;
                answered(&history::Host::energy(guest, edges).await)
            })
        }),
        ("home", "devices") => now(|guest, ()| home::Host::devices(guest)),
        ("home", "place") => now(|guest, ()| home::Host::place(guest)),
        ("home", "states") => now(|guest, (device,)| home::Host::states(guest, device)),
        ("home", "send") => now(|guest, (device, command)| home::Host::send(guest, device, command)),
        ("host", "log") => now(|guest, (level, message)| host::Host::log(guest, level, message)),
        ("host", "wake-in") => now(|guest, (seconds,)| host::Host::wake_in(guest, seconds)),
        ("host", "saved") => now(|guest, ()| host::Host::saved(guest)),
        ("host", "save") => now(|guest, (data,)| host::Host::save(guest, data)),
        ("live", "offer") => now(|guest, (cameras,)| live::Host::offer(guest, cameras)),
        ("live", "ready") => now(|guest, (viewing, servers)| live::Host::ready(guest, viewing, servers)),
        ("live", "tell") => now(|guest, (viewing, signal)| live::Host::tell(guest, viewing, signal)),
        ("live", "failed") => now(|guest, (viewing, reason)| live::Host::failed(guest, viewing, reason)),
        ("maps", "offer") => now(|guest, (plans,)| maps::Host::offer(guest, plans)),
        ("maps", "place") => now(|guest, (device, marks)| maps::Host::place(guest, device, marks)),
        ("matter", "send") => now(|guest, (message,)| matter::Host::send(guest, message)),
        ("mqtt", "subscribe") => now(|guest, (filter,)| mqtt::Host::subscribe(guest, filter)),
        ("mqtt", "publish") => now(|guest, (topic, payload)| mqtt::Host::publish(guest, topic, payload)),
        ("network", "fetch") => now(|guest, (request,)| network::Host::fetch(guest, request)),
        ("network", "connect") => now(|guest, (url, headers)| network::Host::connect(guest, url, headers)),
        ("network", "send") => now(|guest, (connection, message)| network::Host::send(guest, connection, message)),
        ("network", "close") => now(|guest, (connection,)| network::Host::close(guest, connection)),
        ("bluetooth", "open") => now(|guest, (peer,)| bluetooth::Host::open(guest, peer)),
        ("bluetooth", "close") => now(|guest, (peer,)| bluetooth::Host::close(guest, peer)),
        ("bluetooth", "read") => now(|guest, (peer, one)| bluetooth::Host::read(guest, peer, one)),
        ("bluetooth", "write") => now(|guest, (peer, one, data)| bluetooth::Host::write(guest, peer, one, data)),
        ("peers", "open") => now(|guest, (line,)| peers::Host::open(guest, line)),
        ("peers", "send") => now(|guest, (line, data)| peers::Host::send(guest, line, data)),
        ("peers", "close") => now(|guest, (line,)| peers::Host::close(guest, line)),
        ("peers", "wake") => now(|guest, (peer, hardware)| peers::Host::wake(guest, peer, hardware)),
        ("peers", "identity") => now(|guest, ()| peers::Host::identity(guest)),
        ("provider", "offer") => now(|guest, (devices,)| provider::Host::offer(guest, devices)),
        ("provider", "reachable") => now(|guest, (online,)| provider::Host::reachable(guest, online)),
        ("provider", "tell") => now(|guest, (reports,)| provider::Host::tell(guest, reports)),
        ("provider", "describe") => now(|guest, (network,)| provider::Host::describe(guest, network)),
        ("provider", "sent") => now(|guest, (order, expected)| provider::Host::sent(guest, order, expected)),
        ("provider", "failed") => now(|guest, (order, reason)| provider::Host::failed(guest, order, reason)),
        ("provider", "answer") => now(|guest, (ask, outcome)| provider::Host::answer(guest, ask, outcome)),
        ("screens", "answer") => now(|guest, (visit, page)| screens::Host::answer(guest, visit, page)),
        ("sockets", "open") => now(|guest, (host, port, identity, authorities)| {
            sockets::Host::open(guest, host, port, identity, authorities)
        }),
        ("sockets", "send") => now(|guest, (socket, data)| sockets::Host::send(guest, socket, data)),
        ("sockets", "close") => now(|guest, (socket,)| sockets::Host::close(guest, socket)),
        ("tunnel", "opened") => now(|guest, (exposure, route)| tunnel::Host::opened(guest, exposure, route)),
        ("tunnel", "failed") => now(|guest, (exposure, reason)| tunnel::Host::failed(guest, exposure, reason)),
        _ => return None,
    })
}

/// Relie une extension par les noms de ce qu'elle demande. `base` ne contient que
/// ce dont les bibliothèques standard ont besoin.
pub(crate) fn link(engine: &Engine, base: &Linker<Guest>, component: &Component) -> Result<InstancePre<Guest>> {
    let mut linker = base.clone();
    for (name, item) in component.component_type().imports(engine) {
        let Some((interface, version)) = name.strip_prefix(PACKAGE).and_then(|rest| rest.split_once('@')) else {
            continue;
        };
        let ComponentItem::ComponentInstance(asked) = item.ty else { continue };
        if !readable(version) {
            bail!("elle est faite pour l'interface {version}");
        }
        let mut instance = linker.instance(name)?;
        for (function, item) in asked.exports(engine) {
            if !matches!(item.ty, ComponentItem::ComponentFunc(_)) {
                continue;
            }
            match find(interface, function) {
                Some(Call::Now(call)) => instance.func_new(function, move |mut store, ty, given, answer| {
                    let returned = call(store.data_mut(), listed(given))?;
                    write(returned, &ty, answer)
                })?,
                Some(Call::Later(call)) => instance.func_new_async(function, move |mut store, ty, given, answer| {
                    Box::new(async move {
                        let returned = call(store.data_mut(), listed(given)).await?;
                        write(returned, &ty, answer)
                    })
                })?,
                None => bail!("elle demande « {interface}.{function} », que cette version de Genkano ne connaît pas"),
            }
        }
    }
    let prepared = linker.instantiate_pre(component)?;
    let exported = component.component_type();
    if ["start", "handle"].iter().any(|wanted| exported.get_export(engine, wanted).is_none()) {
        bail!("il manque « start » ou « handle »");
    }
    Ok(prepared)
}

/// Les deux fonctions d'une extension en marche.
pub(crate) struct Named {
    start: Func,
    handle: Func,
    event: Type,
}

impl Named {
    pub(crate) async fn instantiate(prepared: &InstancePre<Guest>, store: &mut Store<Guest>) -> Result<Self> {
        store.set_hostcall_fuel(MAX_COPIED);
        let instance = prepared.instantiate_async(&mut *store).await?;
        let mut exported =
            |name: &str| instance.get_func(&mut *store, name).ok_or_else(|| format_err!("il manque « {name} »"));
        let (start, handle) = (exported("start")?, exported("handle")?);
        let event = handle.ty(&*store).params().next().map(|(_, ty)| ty);
        Ok(Self { start, handle, event: event.ok_or_else(|| format_err!("« handle » n'attend rien"))? })
    }

    pub(crate) async fn start(&self, store: &mut Store<Guest>) -> Result<Result<(), String>> {
        let mut answer = [Val::Bool(false)];
        self.start.call_async(store, &[], &mut answer).await?;
        let [answer] = answer;
        read(value(&answer))
    }

    /// Un évènement qu'elle ne connaît pas ne la réveille pas.
    pub(crate) async fn handle(&self, store: &mut Store<Guest>, event: &types::Event) -> Result<()> {
        match val(answered(event)?, &self.event) {
            Some(event) => self.handle.call_async(store, &[event], &mut []).await,
            None => Ok(()),
        }
    }
}

/// Les arguments, comme serde attend un tuple. Sans argument, il attend `null`.
fn listed(given: &[Val]) -> Value {
    if given.is_empty() { Value::Null } else { given.iter().map(value).collect() }
}

fn write(returned: Value, ty: &ComponentFunc, answer: &mut [Val]) -> Result<()> {
    if let (Some(ty), Some(answer)) = (ty.results().next(), answer.first_mut()) {
        *answer = val(returned, &ty).ok_or_else(|| format_err!("cette réponse de Genkano lui est inconnue"))?;
    }
    Ok(())
}

/// Le nom Rust d'un cas : `color-temperature` devient `ColorTemperature`.
fn case(name: &str) -> String {
    let part = |part: &str| {
        let mut letters = part.chars();
        letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect::<String>()
    };
    name.split('-').map(part).collect()
}

/// Le nom Rust d'un champ : `at-s` devient `at_s`.
fn field(name: &str) -> String {
    name.replace('-', "_")
}

/// Une valeur de l'extension, telle que serde l'écrit.
fn value(given: &Val) -> Value {
    let inner = |given: &Option<Box<Val>>| given.as_deref().map_or(Value::Null, value);
    match given {
        Val::Bool(given) => json!(given),
        Val::S8(given) => json!(given),
        Val::U8(given) => json!(given),
        Val::S16(given) => json!(given),
        Val::U16(given) => json!(given),
        Val::S32(given) => json!(given),
        Val::U32(given) => json!(given),
        Val::S64(given) => json!(given),
        Val::U64(given) => json!(given),
        Val::Float32(given) => json!(given),
        Val::Float64(given) => json!(given),
        Val::Char(given) => json!(given),
        Val::String(given) => json!(given),
        Val::List(given) | Val::Tuple(given) => given.iter().map(value).collect(),
        Val::Record(given) => {
            Value::Object(given.iter().map(|(name, given)| (field(name), value(given))).collect::<Map<_, _>>())
        }
        Val::Enum(name) | Val::Variant(name, None) => Value::String(case(name)),
        Val::Variant(name, given) => Value::Object(Map::from_iter([(case(name), inner(given))])),
        Val::Option(given) => inner(given),
        Val::Result(Ok(given)) => json!({ "Ok": inner(given) }),
        Val::Result(Err(given)) => json!({ "Err": inner(given) }),
        // L'interface n'en a pas : un argument lu comme vide est refusé.
        _ => Value::Null,
    }
}

/// La même valeur dans les types de l'extension, ou rien si elle ne la connaît pas.
/// Dans une liste, seul l'élément inconnu disparaît.
fn val(given: Value, ty: &Type) -> Option<Val> {
    Some(match ty {
        Type::Bool => Val::Bool(given.as_bool()?),
        Type::S8 => Val::S8(given.as_i64()?.try_into().ok()?),
        Type::U8 => Val::U8(given.as_u64()?.try_into().ok()?),
        Type::S16 => Val::S16(given.as_i64()?.try_into().ok()?),
        Type::U16 => Val::U16(given.as_u64()?.try_into().ok()?),
        Type::S32 => Val::S32(given.as_i64()?.try_into().ok()?),
        Type::U32 => Val::U32(given.as_u64()?.try_into().ok()?),
        Type::S64 => Val::S64(given.as_i64()?),
        Type::U64 => Val::U64(given.as_u64()?),
        Type::Float64 => Val::Float64(given.as_f64()?),
        Type::String => match given {
            Value::String(given) => Val::String(given),
            _ => return None,
        },
        Type::List(list) => match given {
            Value::Array(given) => {
                let ty = list.ty();
                Val::List(given.into_iter().filter_map(|given| val(given, &ty)).collect())
            }
            _ => return None,
        },
        Type::Record(record) => {
            let Value::Object(mut given) = given else { return None };
            let fields = record.fields().map(|known| {
                // Un champ facultatif que l'hôte n'a pas est vide.
                let given = given.remove(&field(known.name)).unwrap_or(Value::Null);
                Some((known.name.to_owned(), val(given, &known.ty)?))
            });
            Val::Record(fields.collect::<Option<_>>()?)
        }
        Type::Enum(known) => {
            let given = given.as_str()?;
            Val::Enum(known.names().find(|name| case(name) == given)?.to_owned())
        }
        Type::Variant(variant) => {
            let (given, content) = match given {
                Value::String(name) => (name, None),
                Value::Object(given) => given.into_iter().next().map(|(name, content)| (name, Some(content)))?,
                _ => return None,
            };
            let known = variant.cases().find(|known| case(known.name) == given)?;
            let content = match (&known.ty, content) {
                (Some(ty), Some(content)) => Some(Box::new(val(content, ty)?)),
                (None, None) => None,
                _ => return None,
            };
            Val::Variant(known.name.to_owned(), content)
        }
        Type::Option(option) => match given {
            Value::Null => Val::Option(None),
            given => Val::Option(val(given, &option.ty()).map(Box::new)),
        },
        Type::Result(result) => {
            let Value::Object(given) = given else { return None };
            let (outcome, content) = given.into_iter().next()?;
            let (ty, good) = if outcome == "Ok" { (result.ok(), true) } else { (result.err(), false) };
            let content = match ty {
                None => None,
                Some(ty) => Some(Box::new(val(content, &ty).or_else(|| refusal(&ty).filter(|_| !good))?)),
            };
            Val::Result(if good { Ok(content) } else { Err(content) })
        }
        _ => return None,
    })
}

/// Un refus pour une raison nouvelle reste un refus : la dernière raison connue
/// le dit sans en accuser une précise.
fn refusal(ty: &Type) -> Option<Val> {
    match ty {
        Type::Enum(known) => known.names().last().map(|name| Val::Enum(name.to_owned())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use wit_parser::{Resolve, Type as Wit, TypeDefKind, UnresolvedPackageGroup};

    use super::*;

    /// Tout ce que décrit une interface : chaque fonction, champ et cas, avec son type.
    #[derive(Default)]
    struct Described {
        functions: BTreeMap<String, String>,
        cases: BTreeMap<String, String>,
        fields: BTreeMap<String, String>,
    }

    fn described(text: &str) -> Described {
        let mut resolve = Resolve::default();
        resolve.push_group(UnresolvedPackageGroup::parse("extension.wit", text).unwrap()).unwrap();
        let mut all = Described::default();
        for (_, interface) in &resolve.interfaces {
            let owner = interface.name.as_deref().unwrap();
            for (name, function) in &interface.functions {
                let given: Vec<_> = function.params.iter().map(|param| written(&resolve, &param.ty)).collect();
                let answer = function.result.map(|ty| written(&resolve, &ty));
                all.functions.insert(format!("{owner}.{name}"), format!("{given:?} -> {answer:?}"));
            }
            for (name, id) in &interface.types {
                let content = |ty: &Option<Wit>| ty.map_or_else(String::new, |ty| written(&resolve, &ty));
                match &resolve.types[*id].kind {
                    TypeDefKind::Enum(known) => {
                        all.cases.extend(
                            known.cases.iter().map(|case| (format!("{owner}.{name}.{}", case.name), String::new())),
                        );
                    }
                    TypeDefKind::Variant(known) => {
                        all.cases.extend(
                            known.cases.iter().map(|case| (format!("{owner}.{name}.{}", case.name), content(&case.ty))),
                        );
                    }
                    TypeDefKind::Record(known) => {
                        all.fields.extend(
                            known
                                .fields
                                .iter()
                                .map(|one| (format!("{owner}.{name}.{}", one.name), written(&resolve, &one.ty))),
                        );
                    }
                    _ => {}
                }
            }
        }
        all
    }

    fn written(resolve: &Resolve, ty: &Wit) -> String {
        let Wit::Id(id) = ty else { return format!("{ty:?}") };
        let known = &resolve.types[*id];
        let maybe = |ty: &Option<Wit>| ty.map_or_else(|| "_".to_owned(), |ty| written(resolve, &ty));
        match (&known.name, &known.kind) {
            (Some(name), _) => name.clone(),
            (None, TypeDefKind::List(ty)) => format!("list<{}>", written(resolve, ty)),
            (None, TypeDefKind::Option(ty)) => format!("option<{}>", written(resolve, ty)),
            (None, TypeDefKind::Result(both)) => format!("result<{}, {}>", maybe(&both.ok), maybe(&both.err)),
            (None, other) => panic!("type à décrire ici : {other:?}"),
        }
    }

    #[test]
    fn every_function_can_be_called_by_name() {
        let now = described(include_str!("../wit/extension.wit"));
        assert!(now.functions.len() > 30);
        for name in now.functions.keys() {
            let (interface, function) = name.split_once('.').unwrap();
            assert!(find(interface, function).is_some(), "{name} manque dans `find`");
        }
    }

    /// Une extension du magasin n'est pas compilée de nouveau à chaque version.
    #[test]
    fn the_interface_only_grows() {
        let now = described(include_str!("../wit/extension.wit"));
        for (version, text) in [
            ("0.11", include_str!("../wit-past/0.11.wit")),
            ("0.12", include_str!("../wit-past/0.12.wit")),
            ("0.13", include_str!("../wit-past/0.13.wit")),
        ] {
            let past = described(text);
            let same = |past: &BTreeMap<String, String>, now: &BTreeMap<String, String>| {
                for (name, ty) in past {
                    assert_eq!(now.get(name), Some(ty), "{name} a changé depuis la {version}");
                }
            };
            same(&past.functions, &now.functions);
            same(&past.cases, &now.cases);
            same(&past.fields, &now.fields);
            // Une extension plus ancienne ne donne pas un champ ajouté depuis.
            let records: Vec<_> =
                past.fields.keys().filter_map(|name| name.rsplit_once('.')).map(|(one, _)| one).collect();
            for (name, ty) in now.fields.iter().filter(|(name, _)| !past.fields.contains_key(*name)) {
                let known = name.rsplit_once('.').is_some_and(|(record, _)| records.contains(&record));
                assert!(!known || ty.starts_with("option<"), "{name} doit être facultatif");
            }
        }
    }
}
