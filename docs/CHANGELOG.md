# Notes de version

Une section par version, la plus récente en haut. Une ligne par changement visible pour la
personne qui utilise Scribe. La note de version GitHub renvoie à ce fichier au lieu de le
recopier.

## 0.1.91

- L'adresse affichée et copiée dans le site (compte, connexions, guide, clés,
  invitations) est toujours l'adresse principale de Scribe, même si la page a été
  ouverte par l'ancienne adresse.
- Une page ouverte par un humain sur l'ancienne adresse renvoie vers la même page
  sur la nouvelle ; les assistants et applications déjà reliés à l'ancienne adresse
  continuent de fonctionner sans changement.

## 0.1.90

- Un coffre peut maintenant porter ses tâches en cartes, avec un tableau par coffre : une carte
  par tâche, des colonnes à faire, en cours et fait, les cartes bloquées marquées de leur motif.
- `todo` et `start` lisent les tâches ouvertes (les cartes) à côté des notes, en lecture seule.
- `todo` : le compte inclut désormais les cartes venues des notes. `notes` et `taches` donnent
  le détail, et le compte reste la longueur de la liste.
