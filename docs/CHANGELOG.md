# Notes de version

Une section par version, la plus récente en haut. Une ligne par changement visible pour la
personne qui utilise Scribe. La note de version GitHub renvoie à ce fichier au lieu de le
recopier.

## Prochaine version

- Explorateur : les fichiers 3MF de Bambu Studio s’ouvrent avec leurs pièces et leurs couleurs,
  même quand l’archive contient un G-code volumineux ; un modèle trop lourd est signalé sans être
  confondu avec une archive abîmée.
- Explorateur : une note se renomme depuis son aperçu, sans changer son texte ni ses liens, et
  le renommage s’annule d’un bouton.
- Explorateur : une note se met à la corbeille depuis son aperçu et se restaure, tout de suite
  ou plus tard depuis la corbeille du dossier. Rien n’est effacé.

## 0.1.90

- Un coffre peut maintenant porter ses tâches en cartes, avec un tableau par coffre : une carte
  par tâche, des colonnes à faire, en cours et fait, les cartes bloquées marquées de leur motif.
- `todo` et `start` lisent les tâches ouvertes (les cartes) à côté des notes, en lecture seule.
- `todo` : le compte inclut désormais les cartes venues des notes. `notes` et `taches` donnent
  le détail, et le compte reste la longueur de la liste.
