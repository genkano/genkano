# Rusty Home

- Code, identifiants, commandes et options en anglais ; documentation, messages et commits en français.
- Une valeur du modèle est toujours valide : tout nouveau type borné valide aussi sa désérialisation (`#[serde(try_from)]`).
- `unwrap` et `expect` seulement dans les tests ; `unsafe` interdit.
- Un capteur n'a pas de commande. Une commande suit demandée, envoyée, puis confirmée ou échouée.
- Pas de pont Home Assistant avant la v1 : les appareils passent par Zigbee2MQTT (MQTT) ou par matterjs-server (WebSocket). Ce que les deux partagent est dans `crates/link`.
- `crates/matter/tests/nodes.json` vient du vrai serveur Matter : ne pas l'inventer à la main.
- Avant de pousser : `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Interface : couleurs, tailles et durées viennent de `ui/src/lib/styles/tokens.css`, jamais de valeurs en dur. Avant de pousser : `npm run lint`, `npm run check`, `npm test` et `npm run build` dans `ui`.
- Après un changement de la maison simulée, régénérer `ui/src/lib/demo/home.json` (le test donne la commande).
- Les messages de `/api/v1/live` sont écrits deux fois : `crates/server/src/hub.rs` et `ui/src/lib/model.ts`. Changer les deux ensemble. Même règle pour les réponses de `/api/v1/session` (`crates/server/src/api.rs`), `/api/v1/history` (`crates/server/src/history.rs`) et `/api/v1/energy` (`crates/server/src/energy.rs`), et pour les cartes de `/api/v1/boards` (`crates/server/src/boards.rs`) et les extensions de `/api/v1/extensions` (`crates/server/src/extensions.rs`). Les cartes d'une extension viennent de `crates/extension/src/cards.rs` : l'hôte vérifie chaque texte, et l'interface écrit toujours le nom de l'extension dessus.
- Une sauvegarde est copiée, relue et restaurée par `crates/server/src/backups.rs`, avec les mêmes types dans `model.ts`. Une nouvelle table passe par une migration de `store.rs` : une copie faite par une version plus ancienne reste ainsi restaurable. Un fichier gardé hors de la base n'est dans aucune copie.
- Chaque adresse de l'API vérifie la session, et le rôle quand elle change le plan ou les comptes. Un mot de passe, un jeton ou un code n'apparaît jamais dans le journal.
- `installer` : shell POSIX, sans bash, vérifié par `shellcheck -s sh`. Une nouvelle option du serveur utile à un service passe par `write_server_script`. Ne jamais lancer `installer/test.sh` hors d'une machine jetable.
- Une nouvelle couleur de `tokens.css` suit le thème (`oklch(from …)`, comme ses voisines) et entre dans les contrastes de `tokens.test.ts`, vérifiés pour tous les thèmes.
- Extensions : l'hôte vérifie chaque droit et chaque borne, l'extension n'est jamais crue. Elle ne joint le réseau que par l'hôte (`network.rs`), jamais par WASI. Changer `crates/extension/wit/extension.wit` d'une façon incompatible change sa version. Ses tests demandent `rustup target add wasm32-wasip2`, puis `cargo test -p rusty-home-extension -- --include-ignored`.
- Composants d'interface : ceux de UI SDK (`@ui-sdk/svelte`, version bêta fixée), habillés dans `ui/src/lib/components`. Leur documentation est dans `ui/node_modules/@ui-sdk/svelte/docs`. Ne pas refaire à la main une liste, un curseur ou un dialogue.
- Un assistant IA pilote l'interface par le pont `ui/src/lib/agent.svelte.ts` : chaque commande a un nom visible ou un `aria-label` unique dans la page. Un geste qui déverrouille, efface, change le réseau ou s'exécute plus tard porte `confirm` et attend l'accord d'une personne. Les comptes, mots de passe et codes portent `data-agent-hidden`.
- Une couleur presque blanche de `tokens.css` perd sa teinte dans Chrome (`oklch(from …)`, intensité sous 0,02) : prendre du blanc ou une couleur plus vive.
