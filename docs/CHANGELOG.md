# Notes de version

Une section par version, la plus récente en haut. Une ligne par changement visible pour la
personne qui utilise Scribe. La note de version GitHub renvoie à ce fichier au lieu de le
recopier.

## Prochaine version

- La recherche trouve aussi les fichiers par leur nom, par leur note et par le texte lu dans un rapport HTML, un PDF, un JSON ou un fichier texte, sur la page de recherche comme dans l’Explorateur, les valeurs des tableaux sur la page de recherche et dans un dossier, les tableaux de bord sur la page de recherche (à la place de leur fichier manifeste) et leur contenu dans un dossier, et le texte et les étiquettes des notes dans un dossier, sans tenir compte des accents ni des majuscules, avec l’extrait autour du mot trouvé même sans accent, en disant quand seuls les 50 fichiers les plus récents sont montrés, sans jamais montrer les balises ni le code. La recherche des notes par les assistants ignore aussi les accents, les majuscules et les pluriels simples, et son extrait se place autour du mot trouvé ; sur la page de recherche et dans l’Explorateur, l’extrait d’une note pendant une recherche entoure aussi le mot trouvé. Leur liste des fichiers cherche aussi dans la note et le texte extrait de chaque fichier. Une recherche de plusieurs mots, sur la page de recherche, dans l’Explorateur et dans la liste des fichiers des assistants, demande que chacun soit présent, sans tenir compte des accents ni des majuscules. Sur la page de recherche, une note ou un fichier trouvé par son titre passe avant ceux trouvés par le corps. Les apostrophes droites et typographiques sont ignorées, de même que la ligature œ ramenée à « oe ». L’extrait d’un tableau trouvé se place aussi autour du mot trouvé. Le texte lu dans un fichier Markdown est retiré de sa mise en forme et de ses balises HTML, et l’adresse d’un lien n’est pas cherchée. Tout fichier se retrouve par son nom ou par sa note, y compris une image, un modèle 3D ou une archive, même sans texte lisible. Les pluriels en -aux se retrouvent aussi par leur singulier en -al ou -ail (cheval pour chevaux, travail pour travaux). Un dossier se retrouve aussi par son nom sur la page de recherche, et un tableau de bord, une tâche ou une valeur de tableau par son texte ; le corps, le résultat, la raison de blocage ou les commentaires d’une tâche sont cherchés dans un dossier.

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
