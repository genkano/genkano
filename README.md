# Genkano

Domotique locale en Rust, pilotée depuis le plan de la maison.

Genkano relie les appareils Zigbee, Matter et ESPHome, sans compte en ligne et sans Internet pour fonctionner. L'accueil est le plan du logement : on voit d'un coup d'œil ce qui est allumé, et on touche une lampe pour la commander.

- Automatisations écrites comme des phrases, avec une explication de ce qu'elles ont fait
- Scènes, tableaux de bord, énergie, historique et mode tablette murale
- Comptes locaux, connexion chiffrée, sauvegardes chaque nuit, mises à jour avec retour arrière
- Accès à distance sous son propre nom de domaine, par un tunnel Cloudflare, avec double authentification
- Extensions WebAssembly isolées : une extension qui plante ne fait pas tomber la maison
- En français et en anglais

La version 1.0 n'est pas encore sortie. Genkano n'a pas encore été essayé longtemps avec beaucoup de vrais appareils.

## Installer

```sh
curl -fsSL https://raw.githubusercontent.com/Genkano/genkano/main/installer/install.sh | bash
```

Sur Linux 64 bits, Raspberry Pi compris, ou sur macOS avec Homebrew. Ajouter `-s -- --simulation` après `bash` pour essayer une maison simulée, sans appareil. [Installer](docs/installer.md) donne les autres façons, dont Docker et le paquet Debian.

## Documentation

| Page | Pour |
| --- | --- |
| [Installer](docs/installer.md) | Choisir une façon d'installer, brancher la clé Zigbee, relier Matter |
| [Utiliser](docs/utiliser.md) | Premier démarrage, appareils, plan, automatisations, tablette murale |
| [Entretenir](docs/entretenir.md) | Mises à jour, sauvegardes, pannes courantes, sécurité |
| [API](docs/api.md) | Piloter la maison depuis un autre programme |
| [Développer](docs/developper.md) | Lancer depuis le code, architecture, vérifications, performance |
| [Écrire une extension](extensions/README.md) | Kit Rust, permissions, cartes, écrans et signature |

Le [plan du projet](https://claude.ai/artifact/HbXZ3NfP6H2QoCuydKLMow) dit ce qui est fait et ce qui reste.

## Licence

Au choix, [MIT](LICENSE-MIT) ou [Apache 2.0](LICENSE-APACHE). Sauf mention contraire, une contribution proposée à ce projet est offerte sous ces deux licences, sans autre condition. Les fichiers publiés contiennent aussi `NOTICES.txt`, avec les licences des logiciels compris dans Genkano.
