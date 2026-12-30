// SPDX-License-Identifier: AGPL-3.0-only
//! Texts of the harness manager screens (the Harnesses section of the bots workspace).
//! French and English; the screens fetch them through `GET /api/bots/v1/harness/strings`.
//! A test checks that every key the page scripts use is here.

use super::{Label, Language};

/// The entry of the Connections page that opens the Harnesses section.
pub(crate) const CONNECTIONS_NAME: Label = Label("Harnais et comptes", "Harnesses and accounts");
pub(crate) const CONNECTIONS_HINT: Label = Label(
    "Installer pi, OpenCode, Claude Code ou Codex, ajouter un compte de modèles, tester, puis choisir ce que chaque dossier utilise.",
    "Install pi, OpenCode, Claude Code or Codex, add a model account, test it, then choose what each folder uses.",
);

pub(crate) const TABLE: &[(&str, Label)] = &[
    ("page.title", Label("Harnais et comptes", "Harnesses and accounts")),
    ("page.workspace", Label("Espace de travail", "Workspace")),
    ("page.connections", Label("Connexions", "Connections")),
    ("common.copy", Label("Copier", "Copy")),
    ("common.copied", Label("Copié", "Copied")),
    ("common.copy_failed", Label("Copie impossible", "Copy failed")),
    ("common.loading", Label("Chargement…", "Loading…")),
    ("common.theme", Label("Thème", "Theme")),
    ("common.confirm_again", Label("Cliquez encore pour confirmer", "Click again to confirm")),
    ("tab.harnesses", Label("Harnais", "Harnesses")),
    ("tab.accounts", Label("Comptes", "Accounts")),
    ("tab.bindings", Label("Modèles et dossiers", "Models and folders")),
    ("setup.platform", Label("Aucun installateur n'existe pour cette machine (Linux x86-64 et arm64 seulement). Vous pouvez toujours utiliser un programme déjà installé.", "There is no installer for this machine (Linux x86-64 and arm64 only). You can still use a program that is already installed.")),
    ("setup.home", Label("Le dossier des harnais n'est pas configuré (ARCULA_BOTS_HARNESS_HOME).", "The harness folder is not configured (ARCULA_BOTS_HARNESS_HOME).")),
    ("harness.where", Label("Les programmes sont installés dans {home}, par l'utilisateur du serveur, jamais pour tout le système.", "Programs are installed in {home}, by the server user, never system-wide.")),
    ("harness.scan", Label("Chercher les programmes déjà installés", "Look for programs already installed")),
    ("harness.installed", Label("Installé : {version}", "Installed: {version}")),
    ("harness.installing", Label("Installation en cours", "Installing")),
    ("harness.broken", Label("Programme introuvable", "Program missing")),
    ("harness.found_elsewhere", Label("Trouvé sur la machine", "Found on this machine")),
    ("harness.not_installed", Label("Pas installé", "Not installed")),
    ("harness.detected", Label("Copie trouvée (version {version}) :", "Copy found (version {version}):")),
    ("harness.detected_error", Label("ne démarre pas : {error}", "does not start: {error}")),
    ("harness.version_unknown", Label("inconnue", "unknown")),
    ("harness.install", Label("Installer {name}", "Install {name}")),
    ("harness.install_other", Label("Installer une autre version", "Install another version")),
    ("harness.update", Label("Mettre à jour vers {version}", "Update to {version}")),
    ("harness.update_notice", Label("Version {version} disponible", "Version {version} available")),
    ("harness.rollback", Label("Revenir à {version}", "Roll back to {version}")),
    ("harness.remove", Label("Supprimer {version}", "Remove {version}")),
    ("harness.v_installed", Label("installée", "installed")),
    ("harness.v_tested", Label("testée avec Scribe", "tested with Scribe")),
    ("harness.v_young", Label("publiée il y a moins de {days} jours", "published less than {days} days ago")),
    ("harness.node_needed", Label("Demande Node.js {range} sur le PATH de l'utilisateur du serveur.", "Needs Node.js {range} on the server user's PATH.")),
    ("harness.node_bad", Label("Demande Node.js {range}, introuvable ou trop ancien sur le serveur.", "Needs Node.js {range}, missing or too old on the server.")),
    ("harness.job_running", Label("Une installation est déjà en cours pour ce harnais. Rechargez la page dans un instant.", "An installation of this harness is already running. Reload the page in a moment.")),
    ("plan.title", Label("À télécharger : {name} {version}", "To download: {name} {version}")),
    ("plan.version", Label("Version exacte", "Exact version")),
    ("plan.published", Label("Publiée le", "Published")),
    ("plan.age", Label("il y a {days} jours", "{days} days ago")),
    ("plan.license", Label("Licence", "Licence")),
    ("plan.size", Label("Taille du téléchargement", "Download size")),
    ("plan.source", Label("Dépôt officiel", "Official repository")),
    ("plan.destination", Label("Destination", "Destination")),
    ("plan.integrity", Label("Empreinte du paquet (sha512)", "Package fingerprint (sha512)")),
    ("plan.steps", Label("Ce qui va se passer, dans l'ordre", "What will happen, in order")),
    ("plan.packages", Label("Voir les {count} paquets, leur adresse et leur empreinte", "See the {count} packages, their address and fingerprint")),
    ("plan.node_missing", Label("Il faut Node.js {range} sur le PATH de l'utilisateur du serveur. Trouvé : {found}. Installez-le d'abord.", "Node.js {range} is needed on the server user's PATH. Found: {found}. Install it first.")),
    ("plan.node_none", Label("rien", "nothing")),
    ("plan.node_ok", Label("Node.js {found} convient (il faut {range}).", "Node.js {found} is fine ({range} needed).")),
    ("plan.confirm", Label("J'ai lu ce qui sera téléchargé et je confirme l'installation.", "I have read what will be downloaded and I confirm the installation.")),
    ("plan.install", Label("Télécharger et installer ({size})", "Download and install ({size})")),
    ("install.title", Label("Installation de {name}", "Installing {name}")),
    ("install.progress", Label("Progression du téléchargement", "Download progress")),
    ("install.log", Label("Journal détaillé (commandes et adresses)", "Detailed log (commands and addresses)")),
    ("install.cancel", Label("Annuler", "Cancel")),
    ("install.retry", Label("Réessayer", "Try again")),
    ("install.continue", Label("Continuer", "Continue")),
    ("install.stage.prepare", Label("Préparation", "Preparing")),
    ("install.stage.download", Label("Téléchargement", "Downloading")),
    ("install.stage.verify", Label("Vérification de l'empreinte", "Checking the fingerprint")),
    ("install.stage.unpack", Label("Décompression", "Unpacking")),
    ("install.stage.probe", Label("Vérification du démarrage", "Checking that it starts")),
    ("install.stage.activate", Label("Activation", "Activating")),
    ("install.status.running", Label("En cours", "Running")),
    ("install.status.done", Label("Terminé", "Done")),
    ("install.status.failed", Label("Échec", "Failed")),
    ("install.status.cancelled", Label("Annulé", "Cancelled")),
    ("account.list", Label("Comptes", "Accounts")),
    ("account.add", Label("Ajouter un compte", "Add an account")),
    ("account.for", Label("Pour le harnais", "For the harness")),
    ("account.none", Label("Aucun compte pour l'instant.", "No account yet.")),
    ("account.has_credentials", Label("identifiants présents", "credentials present")),
    ("account.no_credentials", Label("pas d'identifiants", "no credentials")),
    ("account.covers", Label("Fournisseurs : {providers}", "Providers: {providers}")),
    ("account.used_by", Label("Utilisé par : {list}", "Used by: {list}")),
    ("account.delete", Label("Supprimer", "Delete")),
    ("account.label", Label("Nom du compte", "Account name")),
    ("account.provider", Label("Fournisseur de modèles", "Model provider")),
    ("account.provider_hint", Label("Par exemple opencode-go pour une clé OpenCode Go. Choisissez dans la liste ou tapez le nom.", "For example opencode-go for an OpenCode Go key. Pick from the list or type the name.")),
    ("account.key", Label("Clé d'API", "API key")),
    ("account.key_hint", Label("La clé est envoyée au serveur puis effacée de cette page. Elle n'est jamais réaffichée, ni écrite dans un journal.", "The key is sent to the server and cleared from this page. It is never shown again, nor written to a log.")),
    ("account.save_key", Label("Enregistrer la clé", "Save the key")),
    ("account.key_saved", Label("Clé enregistrée pour « {name} ».", "Key saved for “{name}”.")),
    ("account.tab_key", Label("Clé d'API", "API key")),
    ("account.tab_import", Label("Importer un fichier auth.json", "Import an auth.json file")),
    ("account.tab_login", Label("Se connecter", "Sign in")),
    ("account.import", Label("Importer le fichier", "Import the file")),
    ("account.import_hint", Label("Envoyez vous-même le fichier auth.json de pi. Scribe ne lit jamais les identifiants d'une installation existante tout seul. Le contenu n'est pas réaffiché.", "Upload your own pi auth.json file. Scribe never reads the credentials of an existing installation by itself. The content is not shown again.")),
    ("account.file", Label("Fichier auth.json", "auth.json file")),
    ("account.file_big", Label("Ce fichier dépasse 1 Mo.", "This file is larger than 1 MB.")),
    ("account.no_file", Label("Choisissez un fichier.", "Choose a file.")),
    ("account.imported_label", Label("pi (fichier importé)", "pi (imported file)")),
    ("account.imported", Label("Fichier importé pour « {name} » ({providers}).", "File imported for “{name}” ({providers}).")),
    ("login.intro.claude", Label("Scribe lance la connexion de Claude Code elle-même et vous montre l'adresse à ouvrir. Le jeton reste dans le dossier de ce compte, géré par Claude Code ; Scribe ne le voit pas.", "Scribe runs Claude Code's own sign-in and shows you the address to open. The token stays in this account's folder, managed by Claude Code; Scribe never sees it.")),
    ("login.intro.codex", Label("Scribe lance la connexion de Codex (code d'appareil) et vous montre l'adresse et le code. Le jeton reste dans le dossier de ce compte, géré par Codex ; Scribe ne le voit pas.", "Scribe runs Codex's device sign-in and shows you the address and the code. The token stays in this account's folder, managed by Codex; Scribe never sees it.")),
    ("login.start", Label("Se connecter à {name}", "Sign in to {name}")),
    ("login.command", Label("Commande lancée :", "Command run:")),
    ("login.starting", Label("Démarrage de la connexion…", "Starting the sign-in…")),
    ("login.open_url", Label("Ouvrez cette adresse dans votre navigateur et connectez-vous :", "Open this address in your browser and sign in:")),
    ("login.copy_url", Label("Copier l'adresse", "Copy the address")),
    ("login.enter_code", Label("Saisissez ce code sur la page :", "Enter this code on the page:")),
    ("login.code", Label("Code affiché par le site", "Code shown by the site")),
    ("login.code_hint", Label("Si le navigateur vous montre un code à la fin, collez-le ici.", "If the browser shows you a code at the end, paste it here.")),
    ("login.send_code", Label("Envoyer le code", "Send the code")),
    ("login.code_sent", Label("Code transmis, un instant…", "Code sent, one moment…")),
    ("login.done", Label("Connexion réussie. Les identifiants sont rangés dans le dossier du compte.", "Signed in. The credentials are kept in the account's folder.")),
    ("login.failed", Label("La connexion a échoué. Lisez la sortie ci-dessous et réessayez.", "The sign-in failed. Read the output below and try again.")),
    ("login.timeout", Label("Le délai de 15 minutes est dépassé.", "The 15 minute limit has passed.")),
    ("login.cancelled", Label("Connexion annulée.", "Sign-in cancelled.")),
    ("login.output", Label("Sortie du programme", "Program output")),
    ("login.cancel", Label("Annuler la connexion", "Cancel the sign-in")),
    ("bind.model", Label("Modèle", "Model")),
    ("bind.model_hint", Label("Tapez le nom du modèle, ou choisissez dans la liste.", "Type the model name, or pick from the list.")),
    ("bind.model_hint_pi", Label("Au format fournisseur/modèle, par exemple opencode-go/deepseek-v4.1-flash.", "In provider/model form, for example opencode-go/deepseek-v4.1-flash.")),
    ("bind.effort", Label("Effort de réflexion", "Thinking effort")),
    ("bind.effort_default", Label("Valeur par défaut du programme", "The program's default")),
    ("bind.effort_none", Label("Ce harnais ne propose pas de niveaux fixes.", "This harness offers no fixed levels.")),
    ("bind.models_loading", Label("Recherche des modèles du compte…", "Looking up the account's models…")),
    ("bind.models_found", Label("{count} modèles trouvés par le programme.", "{count} models found by the program.")),
    ("bind.models_documented", Label("Alias documentés par l'éditeur ; vous pouvez aussi taper un nom complet.", "Aliases documented by the vendor; you can also type a full name.")),
    ("bind.models_manual", Label("Aucune liste disponible : tapez le nom du modèle.", "No list available: type the model name.")),
    ("bind.preset", Label("Préréglage : {model} {effort}", "Preset: {model} {effort}")),
    ("bind.save", Label("Enregistrer", "Save")),
    ("bind.saved", Label("Enregistré sous « {id} ».", "Saved as “{id}”.")),
    ("test.hint", Label("Un vrai tour de conversation d'une ligne, sans outil, plafonné à 0,25 dollar. Il utilise un peu de votre quota.", "A real one-line turn, with no tools, capped at 0.25 US dollars. It uses a little of your quota.")),
    ("test.run", Label("Tester la connexion", "Test the connection")),
    ("test.running", Label("Test en cours…", "Testing…")),
    ("test.ok", Label("Ça marche.", "It works.")),
    ("test.model", Label("Modèle", "Model")),
    ("test.version", Label("Version du programme", "Program version")),
    ("test.tokens", Label("Jetons", "Tokens")),
    ("test.tokens_value", Label("{input} en entrée, {output} en sortie, {cached} en cache", "{input} in, {output} out, {cached} cached")),
    ("test.cost", Label("Coût estimé", "Estimated cost")),
    ("test.elapsed", Label("Durée", "Time")),
    ("provider.list", Label("Configurations prêtes à l'emploi", "Ready-to-use setups")),
    ("provider.intro", Label("Une configuration relie un harnais, un compte, un modèle et un effort. Les dossiers choisissent ensuite celle qu'ils utilisent.", "A setup ties a harness, an account, a model and an effort. Folders then choose which one they use.")),
    ("provider.none", Label("Aucune configuration. Ajoutez-en une avec l'assistant ou depuis l'onglet Comptes.", "No setup yet. Add one with the wizard or from the Accounts tab.")),
    ("provider.test", Label("Tester", "Test")),
    ("provider.delete", Label("Supprimer", "Delete")),
    ("provider.no_model", Label("Modèle non choisi", "No model chosen")),
    ("provider.program_missing", Label("programme introuvable", "program missing")),
    ("provider.no_credentials", Label("identifiants absents", "credentials missing")),
    ("folder.title", Label("Dossiers", "Folders")),
    ("folder.intro", Label("Chaque dossier hérite de son parent tant qu'on ne lui choisit rien. Un champ laissé vide reste hérité.", "Each folder inherits from its parent until you choose something for it. An empty field stays inherited.")),
    ("folder.none", Label("Aucun dossier pour l'instant.", "No folders yet.")),
    ("folder.edit", Label("Modifier", "Edit")),
    ("folder.save", Label("Enregistrer", "Save")),
    ("folder.provider", Label("Configuration", "Setup")),
    ("folder.inherit", Label("Hérité", "Inherited")),
    ("folder.inherited", Label("hérité de {from}", "inherited from {from}")),
    ("folder.unset", Label("non défini", "not set")),
    ("wizard.title", Label("Premiers pas : mettre un harnais au travail", "First steps: put a harness to work")),
    ("wizard.lead", Label("Cinq étapes : choisir un programme, l'installer, ajouter un compte, tester, puis le brancher sur un dossier. Rien n'est installé sans votre accord.", "Five steps: pick a program, install it, add an account, test, then bind it to a folder. Nothing is installed without your agreement.")),
    ("wizard.steps", Label("Étapes", "Steps")),
    ("wizard.step.pick", Label("Choisir", "Pick")),
    ("wizard.step.install", Label("Installer", "Install")),
    ("wizard.step.account", Label("Compte", "Account")),
    ("wizard.step.test", Label("Tester", "Test")),
    ("wizard.step.folder", Label("Dossier", "Folder")),
    ("wizard.pick_intro", Label("Un harnais est le programme qui fait tourner un agent. Choisissez celui que vous voulez utiliser.", "A harness is the program that runs an agent. Pick the one you want to use.")),
    ("wizard.scan", Label("Chercher les programmes déjà installés", "Look for programs already installed")),
    ("wizard.choose", Label("Choisir ce harnais", "Pick this harness")),
    ("wizard.use_installed", Label("Continuer avec la version installée", "Continue with the installed version")),
    ("wizard.use_found", Label("Utiliser la copie trouvée", "Use the copy found")),
    ("wizard.install_intro", Label("Voici exactement ce qui sera téléchargé pour {name}. Lisez, puis confirmez.", "Here is exactly what will be downloaded for {name}. Read it, then confirm.")),
    ("wizard.account_intro", Label("Un compte donne accès aux modèles. Ajoutez-en un pour {name}, ou prenez un compte existant.", "An account gives access to models. Add one for {name}, or use an existing one.")),
    ("wizard.existing_accounts", Label("Comptes existants", "Existing accounts")),
    ("wizard.new_account", Label("Nouveau compte", "New account")),
    ("wizard.use_account", Label("Utiliser ce compte", "Use this account")),
    ("wizard.next", Label("Suivant", "Next")),
    ("wizard.back", Label("Retour", "Back")),
    ("wizard.test_intro", Label("Choisissez un modèle et un effort, enregistrez, puis lancez le test.", "Choose a model and an effort, save, then run the test.")),
    ("wizard.test_title", Label("Essai de la connexion", "Connection test")),
    ("wizard.folder_intro", Label("Dernière étape : choisissez la configuration d'un dossier. Les dossiers qui en dépendent l'héritent.", "Last step: choose the setup of a folder. The folders under it inherit it.")),
    ("wizard.done", Label("C'est prêt : la configuration « {id} » est enregistrée. Choisissez ci-dessous les dossiers qui l'utilisent.", "Ready: the setup “{id}” is saved. Choose below which folders use it.")),
    ("wizard.finish", Label("Terminer", "Finish")),
    ("wizard.skip", Label("Passer l'assistant", "Skip the wizard")),
    ("wizard.reopen", Label("Rouvrir l'assistant", "Open the wizard again")),
    ("err.unknown", Label("Une erreur inattendue s'est produite.", "An unexpected error happened.")),
    ("err.offline", Label("Le serveur ne répond pas.", "The server cannot be reached.")),
    ("err.credential_missing", Label("Aucun identifiant pour ce compte.", "This account has no credentials.")),
    ("err.credential_missing.hint", Label("Ajoutez une clé ou connectez le compte dans l'onglet Comptes.", "Add a key or sign the account in from the Accounts tab.")),
    ("err.credentials_missing", Label("Ce compte n'a pas encore d'identifiants.", "This account has no credentials yet.")),
    ("err.credentials_missing.hint", Label("Ajoutez une clé ou connectez le compte, puis recommencez.", "Add a key or sign the account in, then try again.")),
    ("err.unauthenticated", Label("Le compte n'est pas connecté, ou la clé est refusée.", "The account is not signed in, or the key is refused.")),
    ("err.unauthenticated.hint", Label("Reconnectez le compte (abonnement) ou remplacez la clé.", "Sign the account in again (subscription) or replace the key.")),
    ("err.over_budget", Label("Le plafond de dépense de la session est atteint.", "The session spending cap was reached.")),
    ("err.over_budget.hint", Label("Augmentez le plafond de la configuration ou vérifiez le quota du compte.", "Raise the cap of the setup or check the account's quota.")),
    ("err.sandbox_unavailable", Label("Le bac à sable n'est pas disponible sur cette machine.", "The sandbox is not available on this machine.")),
    ("err.sandbox_unavailable.hint", Label("Sans bac à sable, un agent ne démarre pas. Consultez la page sur le bac à sable dans la documentation.", "Without the sandbox an agent does not start. See the sandbox page of the documentation.")),
    ("err.version_refused", Label("La version du programme n'est pas acceptée par Scribe.", "Scribe does not accept this program version.")),
    ("err.version_refused.hint", Label("Installez la version testée depuis l'onglet Harnais.", "Install the tested version from the Harnesses tab.")),
    ("err.model_unavailable", Label("Ce modèle n'est pas disponible avec ce compte.", "This model is not available with this account.")),
    ("err.model_unavailable.hint", Label("Choisissez un modèle dans la liste du compte, ou vérifiez que le fournisseur est bien couvert.", "Pick a model from the account's list, or check that the provider is covered.")),
    ("err.executable_unavailable", Label("Le programme est introuvable ou ne démarre pas.", "The program is missing or does not start.")),
    ("err.executable_unavailable.hint", Label("Réinstallez-le depuis l'onglet Harnais.", "Install it again from the Harnesses tab.")),
    ("err.native_memory", Label("Le programme garde une mémoire à lui, ce que Scribe refuse.", "The program keeps a memory of its own, which Scribe refuses.")),
    ("err.timeout", Label("Le programme n'a pas répondu à temps.", "The program did not answer in time.")),
    ("err.timeout.hint", Label("Vérifiez la connexion réseau du serveur et réessayez.", "Check the server's network connection and try again.")),
    ("err.provider_error", Label("Le fournisseur a renvoyé une erreur.", "The provider returned an error.")),
    ("err.integrity_mismatch", Label("Un paquet téléchargé ne correspond pas à son empreinte. Rien n'a été installé.", "A downloaded package does not match its fingerprint. Nothing was installed.")),
    ("err.integrity_mismatch.hint", Label("Ne réessayez pas à l'aveugle : signalez-le, le registre ou le réseau a peut-être été altéré.", "Do not just retry: report it, the registry or the network may have been tampered with.")),
    ("err.download_failed", Label("Le téléchargement a échoué.", "The download failed.")),
    ("err.download_failed.hint", Label("Vérifiez que le serveur joint registry.npmjs.org en HTTPS, puis réessayez.", "Check that the server can reach registry.npmjs.org over HTTPS, then try again.")),
    ("err.disk_space", Label("Pas assez de place disque.", "Not enough disk space.")),
    ("err.disk_space.hint", Label("Libérez de l'espace dans le dossier des harnais.", "Free some space in the harness folder.")),
    ("err.node_missing", Label("Node.js manque ou est trop ancien.", "Node.js is missing or too old.")),
    ("err.node_missing.hint", Label("Installez Node.js pour l'utilisateur du serveur, puis réessayez.", "Install Node.js for the server user, then try again.")),
    ("err.not_installed", Label("Ce harnais n'est pas installé.", "This harness is not installed.")),
    ("err.too_young", Label("Cette version est trop récente pour être proposée.", "This version is too new to be offered.")),
    ("err.plan_changed", Label("Ce qui sera installé a changé depuis l'affichage. Relisez-le.", "What will be installed changed since it was shown. Review it again.")),
    ("err.busy", Label("Une opération du même type est déjà en cours.", "An operation of the same kind is already running.")),
    ("err.bad_archive", Label("Un paquet contient un chemin ou un lien dangereux. Rien n'a été installé.", "A package holds an unsafe path or link. Nothing was installed.")),
    ("err.probe_failed", Label("Le programme a été installé mais ne démarre pas.", "The program was installed but does not start.")),
    ("err.probe_failed.hint", Label("Lisez le détail : il manque souvent une dépendance sur la machine.", "Read the detail: a dependency is often missing on the machine.")),
    ("err.unsupported_platform", Label("Aucun installateur pour cette machine.", "No installer for this machine.")),
    ("err.not_configured", Label("Le dossier des harnais n'est pas configuré.", "The harness folder is not configured.")),
    ("err.not_configured.hint", Label("Définissez ARCULA_BOTS_HARNESS_HOME et redémarrez Scribe.", "Set ARCULA_BOTS_HARNESS_HOME and restart Scribe.")),
    ("err.providers_home_unset", Label("Le dossier des comptes n'est pas configuré.", "The accounts folder is not configured.")),
    ("err.providers_home_unset.hint", Label("Définissez ARCULA_BOTS_PROVIDERS_HOME et redémarrez Scribe.", "Set ARCULA_BOTS_PROVIDERS_HOME and restart Scribe.")),
    ("err.in_use", Label("Ce compte ou cette configuration est encore utilisé.", "This account or setup is still in use.")),
    ("err.invalid", Label("Une valeur est refusée.", "A value was refused.")),
    ("err.no_executable", Label("Le paquet ne contient pas de programme pour cette machine.", "The package holds no program for this machine.")),
    ("err.bad_source", Label("Une adresse de téléchargement n'est pas celle du registre officiel.", "A download address is not the official registry's.")),
    ("err.too_large", Label("Un paquet dépasse la taille limite.", "A package is larger than the limit.")),
    ("err.already_installed", Label("Cette version est déjà installée.", "This version is already installed.")),
    ("err.login_failed", Label("La connexion n'a pas pu démarrer.", "The sign-in could not start.")),
    ("err.invalid_code", Label("Le code est vide ou contient des espaces.", "The code is empty or has spaces.")),
    ("err.not_running", Label("La connexion n'attend plus de code.", "The sign-in is not waiting for a code.")),
    ("err.exists", Label("Une configuration de ce nom existe déjà.", "A setup with this name already exists.")),
];

pub(crate) fn table(language: Language) -> serde_json::Map<String, serde_json::Value> {
    TABLE
        .iter()
        .map(|(key, label)| {
            let text = match language {
                Language::French => label.0,
                Language::English => label.1,
            };
            ((*key).to_string(), serde_json::Value::String(text.to_string()))
        })
        .collect()
}

/// The keys the page scripts use, taken from the files themselves.
#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPTS: &[&str] = &[
        include_str!("../assets/bots/js/harness/accounts.js"),
        include_str!("../assets/bots/js/harness/bindings.js"),
        include_str!("../assets/bots/js/harness/harnesses.js"),
        include_str!("../assets/bots/js/harness/install.js"),
        include_str!("../assets/bots/js/harness/main.js"),
        include_str!("../assets/bots/js/harness/ui.js"),
        include_str!("../assets/bots/js/harness/wizard.js"),
        include_str!("../assets/bots/js/harness/errors.js"),
    ];

    fn has(key: &str) -> bool {
        TABLE.iter().any(|(k, _)| *k == key)
    }

    #[test]
    fn every_key_the_scripts_use_has_both_languages() {
        let mut checked = 0;
        for script in SCRIPTS {
            let mut rest = *script;
            while let Some(at) = rest.find("t(\"") {
                let after = &rest[at + 3..];
                let end = after.find('"').unwrap();
                let key = &after[..end];
                if !(at > 0 && rest.as_bytes()[at - 1].is_ascii_alphanumeric()) {
                    assert!(has(key), "missing key {key}");
                    checked += 1;
                }
                rest = &after[end..];
            }
        }
        assert!(checked > 150, "{checked}");
        // The keys built from a variable.
        for stage in ["prepare", "download", "verify", "unpack", "probe", "activate"] {
            assert!(has(&format!("install.stage.{stage}")));
        }
        for status in ["running", "done", "failed", "cancelled"] {
            assert!(has(&format!("install.status.{status}")));
        }
        for key in ["login.intro.claude", "login.intro.codex", "tab.harnesses", "tab.accounts", "tab.bindings", "wizard.step.pick", "wizard.step.install", "wizard.step.account", "wizard.step.test", "wizard.step.folder"] {
            assert!(has(key), "{key}");
        }
    }

    #[test]
    fn the_table_is_complete_in_both_languages_and_keeps_placeholders() {
        let mut seen = std::collections::BTreeSet::new();
        for (key, label) in TABLE {
            assert!(seen.insert(*key), "duplicate {key}");
            assert!(!label.0.is_empty() && !label.1.is_empty(), "{key}");
            let holes = |t: &str| {
                let mut v: Vec<String> = t.split('{').skip(1).filter_map(|p| p.split('}').next()).map(str::to_string).collect();
                v.sort();
                v
            };
            assert_eq!(holes(label.0), holes(label.1), "placeholders differ in {key}");
        }
    }

    #[test]
    fn every_error_code_of_the_script_has_a_sentence() {
        let errors = include_str!("../assets/bots/js/harness/errors.js");
        let start = errors.find("const KNOWN").unwrap();
        let block = &errors[start..errors[start..].find("]);").unwrap() + start];
        let mut count = 0;
        for word in block.split('"').skip(1).step_by(2) {
            assert!(has(&format!("err.{word}")) || word == "offline" && has("err.offline"), "no sentence for {word}");
            count += 1;
        }
        assert!(count > 30);
        let hints = &errors[errors.find("const HINTS").unwrap()..];
        let hints = &hints[..hints.find("]);").unwrap()];
        for word in hints.split('"').skip(1).step_by(2) {
            assert!(has(&format!("err.{word}.hint")), "no hint for {word}");
        }
    }
}
