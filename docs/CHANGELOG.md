# Notes de version

Une section par version, la plus récente en haut. Une ligne par changement visible pour la
personne qui utilise Scribe. La note de version GitHub renvoie à ce fichier au lieu de le
recopier.

## 0.1.96

- Explorer on a phone with large text: the bottom tab bar, the add button and the sort line stay on one line; note and table previews are no longer cut through a line.
- Phone list: a folder says it is a folder.

## Mac app 0.2.0

- Settings › iCloud: the meeting choices (suggest, record on its own, keep the audio, icon, watched apps) are copied to iCloud Drive and picked up on your other Macs; the latest one wins, “Restore” brings back the previous state, and nothing that protects less is applied without confirmation on that Mac. Neither notes nor sign-in details go into that file.

## 0.1.95

- Explorer: files, tables and dashboards can be renamed, moved to another folder (with who will have access, and a way back), moved to the trash and restored, keeping their identifier and content.
- Explorer: a folder inside a vault can be renamed, moved and, once empty, moved to the trash and restored.
- Explorer: a table read by a dashboard stays in its folder with it.

## 0.1.94

- Explorer: a project folder shows the render of its cover page; a folder without a render keeps its icon.
- Explorer: on phones, the sort and view buttons are 44 px high, like the other controls.
- Explorer: undoing a move keeps the list view, sort, search and page.

## 0.1.93

- Suivi : un dépôt privé s’ouvre quand la clé GitHub en lecture seule du serveur est posée dans `code/github.token`, sans changer les dépôts publics.

## 0.1.92

- Les outils `remember`, `remember_many` et `supersede` demandent aux assistants un texte télégraphique, sans articles ni remplissage, en gardant exacts chiffres, dates, noms, chemins, identifiants et négations ; le texte destiné à une personne reste entier.
- Explorateur : une pièce 3MF imprimée en noir garde un relief et des arêtes lisibles à l’aperçu, sans changer sa couleur ni les autres teintes.
- Les descriptions d'outils, l'aide, les guides et les consignes de départ sont plus courts, en style télégraphique ; les schémas ne répètent plus les descriptions de paramètres évidentes.
- Les messages de refus et d'avertissement sont plus courts.
- Les réponses des outils omettent les champs vides, sauf les repères utiles (fin de page, espace par défaut, note produite, tâche absente) ; le texte des notes n'est jamais modifié.
- `recall` (et l’ancien `memory_search`) renvoie des extraits plus courts (120 caractères) avec
  le passage autour du mot cherché, même pour un seul résultat ; `read` donne la note entière et
  `full: true` donne tous les textes entiers.
- `write_debt` n'est plus qu'un nombre dans `access` et `recall` ; le détail (message, exemples)
  reste dans `start`.
- `stats` ne renvoie plus que les totaux par défaut ; `detail: true` ajoute le détail par espace.
- `base_list` ne donne plus les colonnes par défaut ; `base` (identifiant, préfixe ou nom) donne
  une seule table avec ses colonnes, `full: true` leur détail.
- `base_rows` coupe les valeurs texte de plus de 200 caractères (`truncated` nomme les colonnes,
  `full: true` donne le texte entier) ; `todo` coupe les corps de notes à 500 caractères
  (`truncated: true`, `full: true` pour le texte entier). Les identifiants et titres restent.
- Explorateur : les fichiers 3MF de Bambu Studio s’ouvrent avec leurs pièces et leurs couleurs,
  même quand l’archive contient un G-code volumineux ; un modèle trop lourd est signalé sans être
  confondu avec une archive abîmée.
- Explorateur : une note se déplace vers un autre dossier depuis son aperçu, avec les lecteurs
  avant et après, et le déplacement s’annule.
- Explorateur : une note se renomme depuis son aperçu, sans changer son texte ni ses liens, et
  le renommage s’annule d’un bouton.
- Explorateur : une note se met à la corbeille depuis son aperçu et se restaure, tout de suite
  ou plus tard depuis la corbeille du dossier. Rien n’est effacé.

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
