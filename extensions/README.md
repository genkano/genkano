# Écrire une extension

Une extension est un crate Rust compilé en WebAssembly. Elle voit la maison à travers `rusty-home-kit`, et seulement ce que la personne a accepté.

## Les exemples

| Dossier | Ce qu'elle fait |
| --- | --- |
| `window-heating` | Baisse le chauffage d'une pièce à 7 °C quand sa fenêtre reste ouverte plus d'une minute, puis remet la température d'avant. La fenêtre et le radiateur doivent être placés dans la même pièce du plan. |
| `heat-shield` | Ferme les volets à 10 % une fois par jour, quand il fait déjà 24 °C et que la météo annonce 28 °C ou plus. Elle ne les rouvre pas. L'endroit de la maison doit être réglé. |

Une personne garde le dernier mot : un chauffage réglé à la main ou un volet rouvert n'est pas changé de nouveau.

La météo vient d'[Open-Meteo](https://open-meteo.com), gratuit pour un usage non commercial, sous licence CC BY 4.0. Il reçoit l'adresse Internet de la maison et son endroit, à une dizaine de kilomètres près.

## Compiler et essayer

```sh
rustup target add wasm32-wasip2
cd extensions
cargo build --release --target wasm32-wasip2
```

Les programmes sont dans `target/wasm32-wasip2/release`. Un administrateur les installe depuis l'écran `/extensions/`. La maison simulée suffit pour essayer.

## Créer la sienne

Copier `window-heating`, l'ajouter aux `members` de `Cargo.toml`, puis changer trois fichiers.

`Cargo.toml` : le nom du crate. `crate-type = ["cdylib", "rlib"]` est nécessaire.

`manifest.json` : la fiche, montrée à la personne avant qu'elle accepte.

```json
{
  "id": "night-light",
  "name": "Veilleuse",
  "version": "0.1.0",
  "description": "Allume les lampes quand quelqu'un passe.",
  "permissions": {
    "read": ["occupancy"],
    "control": ["power"]
  }
}
```

| Permission | Effet |
| --- | --- |
| `read` | Les valeurs que l'extension peut lire et suivre |
| `control` | Les réglages qu'elle peut changer |
| `network` | Les serveurs qu'elle peut joindre, comme `https://api.example.com` |
| `place` | L'endroit de la maison, arrondi à 0,1 degré |

`src/lib.rs` : le programme.

```rust
use rusty_home_kit::{Capability, Command, Event, Extension, State, extension, home, log};

struct NightLight;

extension!(NightLight, "manifest.json");

impl Extension for NightLight {
    fn start() -> Result<Self, String> {
        Ok(Self)
    }

    fn handle(&mut self, event: Event) {
        let Event::StateChanged(change) = event else { return };
        if !matches!(change.state, State::Occupancy(true)) {
            return;
        }
        for device in home::devices() {
            if device.capabilities.contains(&Capability::Power)
                && let Err(refusal) = home::send(&device.id, Command::SetPower(true))
            {
                log::warning(&format!("{} : {refusal:?}", device.name));
            }
        }
    }
}
```

`crates/extension/wit/extension.wit` décrit toute l'interface. Les températures sont en dixièmes de degré.

## Ce qu'il faut savoir

- `start` a 10 secondes, chaque évènement 2 secondes. Pour attendre, `wake_in` envoie `Event::Timer` plus tard. Un nouvel appel remplace le précédent.
- Une extension qui plante est relancée, et repart de `start`. `save` garde jusqu'à 64 Ko d'un démarrage à l'autre, `saved` les rend.
- Elle a 32 Mo de mémoire, 60 commandes et 60 demandes réseau par minute. Elle n'a ni fichiers ni accès direct au réseau.
- `network::fetch` rend un numéro, et la réponse arrive plus tard dans `Event::Answered`.
- Après un redémarrage, un appareil peut mettre un moment à annoncer ses valeurs : ne rien décider sans les connaître.
- L'interface est encore expérimentale. Une extension compilée pour une autre version est refusée et doit être compilée de nouveau.
