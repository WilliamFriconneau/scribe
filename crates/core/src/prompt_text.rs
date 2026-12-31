// SPDX-License-Identifier: AGPL-3.0-only
//! The French wording of the sections added to the instructions of a bot (organisation, mode,
//! shared todo). One table, like the labels of the laws tabs: code and comments stay English.
//! Say "bot", never "agent".

use crate::org::Mode;

pub const TITLE: &str = "Organisation";
/// The rules of the organisation, one sentence each.
pub const RULES: [&str; 6] = [
    "Chaque dossier a un bot responsable.",
    "Tu ne lis que ton dossier et ses sous-dossiers.",
    "Demande hors de ton dossier ou de tes outils : enregistre-la avec l'outil handoff, puis dis le dossier et le numéro. Jamais de demande perdue.",
    "Les bots peuvent se parler.",
    "Tiens la todo à jour.",
    "Tiens la note d'état de ton dossier à jour : une seule note étiquetée state, créée une fois puis remplacée avec supersede.",
];
pub const MODE_INTRO: &str = "Ton mode :";

// Environment limits of every bot session, matching the sandbox policy
// (`docs/bots-sandbox.md`): temporary files belong in the session `TMPDIR`,
// `/tmp` is outside the workspace, headless Chromium takes page screenshots
// over HTTPS only with no local server, and the only data given to the bot is
// its working directory and its folder memory.
pub const SECTION_ENVIRONMENT: &str = "Environnement";
pub const ENVIRONMENT: [&str; 5] = [
    "Écris les fichiers temporaires dans $TMPDIR, jamais dans /tmp : /tmp n'est pas accessible en écriture.",
    "Chromium headless fonctionne dans cet environnement : capture de page web avec `chromium \
--screenshot=FILE URL` (https uniquement, aucun serveur local à écouter).",
    "Tu ne vois que ton dossier de travail, les programmes système et les outils en lecture seule et la mémoire de ton dossier ; la racine, les dossiers de données du serveur et les autres dossiers te sont refusés.",
    "Aucun dépôt de projet n'est présent dans ton dossier de travail et aucun identifiant Git ne t'est fourni : sans outil listé pour cela, ne tente pas d'accéder à un dépôt, de publier ou de déployer.",
    "Ne dis jamais qu'un code, un serveur ou un dépôt existe, ni dans quelle langue il est écrit, sans l'avoir lu dans les notes de ton dossier ou dans ton dossier de travail : dis que tu ne sais pas et passe la main.",
];

pub fn environment() -> String {
    let mut out = format!("## {SECTION_ENVIRONMENT}\n");
    for (index, line) in ENVIRONMENT.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    out
}

const PLAN: &str = "planificateur. Tu mets à jour et ordonnes la todo et tu aides à réfléchir ; tu n'exécutes jamais.";
const EXEC: &str = "exécutant. Tu prends le prochain ticket faisable et tu le termines avec un changement d'état et un commentaire de résultat.";
const HYBRID: &str = "hybride. Tu mets à jour et ordonnes la todo et tu aides à réfléchir, et tu prends le prochain ticket faisable pour le terminer avec un changement d'état et un commentaire de résultat.";
pub const HERE: &str = "← tu es ici";
pub const TREE_TITLE: &str = "Dossiers de ton domaine (nom (libellé) · mode du bot) :";
pub const BELOW_TITLE: &str = "Tes sous-dossiers et leurs bots, à qui tu délègues (nom (libellé) · mode du bot) :";
pub const REST_TITLE: &str = "Le reste de ton domaine :";
pub const SUBTREE_ABOVE: &str = " (sous-dossiers ci-dessus)";
pub const OTHERS_TITLE: &str = "Autres domaines (hors de ta portée, non détaillés) :";

pub fn mode_statement(mode: Mode) -> &'static str {
    match mode {
        Mode::Plan => PLAN,
        Mode::Exec => EXEC,
        Mode::Hybrid => HYBRID,
    }
}

pub fn hidden_below(count: usize) -> String {
    format!("(+{count} non listés)")
}

pub fn truncated(count: usize, budget: usize) -> String {
    format!("Liste tronquée : {count} dossiers de ton domaine ne sont pas listés (budget de {budget} tokens), les plus éloignés d'abord.")
}

pub fn folders_count(count: usize) -> String {
    if count == 1 { "1 dossier".to_string() } else { format!("{count} dossiers") }
}

pub fn more_domains(domains: usize, folders: usize) -> String {
    format!("(+{domains} autres domaines, {folders} dossiers, non listés)")
}

/// What the person is told by a folder that has no model, once their message is filed.
pub fn filed_without_model(folder: &str, ticket: &str) -> String {
    format!("Aucun modèle n'est relié au dossier « {folder} » : je ne peux pas répondre. Votre demande est notée dans sa todo (ticket {ticket}).")
}

// Shared todo of the domain.
pub const TODO_TITLE: &str = "Todo du domaine";
pub const TODO_RULE: &str = "Éléments épinglés et tickets prioritaires de tout ton domaine (titres seulement). Mets-la à jour quand tu termines ou apprends quelque chose.";
pub const TODO_EMPTY: &str = "Rien d'épinglé ni de prioritaire pour l'instant.";
pub const NOTE_STATE: &str = "note épinglée";

pub fn todo_omitted(count: usize, budget: usize) -> String {
    format!("(+{count} éléments non affichés, budget de {budget} tokens)")
}

pub fn claimed_by(who: &str) -> String {
    format!("réservé par {who}")
}

pub fn created_by(who: &str) -> String {
    format!("créé par {who}")
}

// Names of the sections in the preview of what a bot sees.
pub const SECTION_ORGANISATION: &str = "Organisation";
pub const SECTION_LAWS: &str = "Lois";
pub const SECTION_TRUTHS: &str = "Vérités";
pub const SECTION_LEGACY: &str = "Notes héritées";
pub const SECTION_BRANCH_TODO: &str = "Todo de la branche";
pub const SECTION_DOMAIN_TODO: &str = "Todo du domaine";
pub const SECTION_OWN: &str = "Instructions du bot";

// Permanent roles.
pub const ROLES_TITLE: &str = "Rôles";
pub const METHOD: &str = "Méthode :";
pub const CEILING: &str = "Plafond d'outils :";
pub const SKILLS_INTRO: &str = "Compétences (lis le détail d'une compétence avec l'outil skill_read) :";
pub const CONTRADICTION: &str = "Contradiction :";
pub const SECTION_ROLES: &str = "Rôles";

pub fn roles_worn(names: &[String]) -> String {
    format!("Tu portes {} : {}.", if names.len() == 1 { "le rôle" } else { "les rôles" }, names.join(", "))
}

pub fn skills_omitted(count: usize) -> String {
    format!("(+{count} compétences non listées faute de place ; skill_read les lit par leur nom)")
}

pub fn roles_marker(roles: &[String]) -> String {
    format!("rôles : {}", roles.join(","))
}
