# Rusty Home

Domotique locale en Rust, pilotée depuis le plan de la maison.

Le projet en est à la phase 0 : le modèle de données et une maison simulée existent, mais aucun vrai appareil ne répond encore.

- [Plan du projet](https://claude.ai/artifact/HbXZ3NfP6H2QoCuydKLMow)
- [Maquettes, direction Plan vivant](https://claude.ai/artifact/SA1jmuQwtnKMBAQBeTsMHF)

## Essayer

Avec Rust 1.100 ou plus récent :

```sh
cargo run -p rusty-home-sim -- maison
cargo run -p rusty-home-sim -- evenements 50
```

## Organisation

| Dossier | Contenu |
| --- | --- |
| `crates/model` | Plan, pièces, appareils, capacités, états, commandes et événements |
| `crates/sim` | Maison simulée de 20 pièces et 502 entités, toujours identique pour une même graine |

Les distances du plan sont en centimètres et les températures en dixièmes de degré.

## Vérifier

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
