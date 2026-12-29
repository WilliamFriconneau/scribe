// SPDX-License-Identifier: AGPL-3.0-only
// Every string of the workspace, in French and in English (ticket #280). Keys are shared;
// "{name}" is replaced by a value; "x.one" / "x.other" are the singular and plural of "x".
// scripts/e2e/workspace-layout.mjs checks that both languages have the same keys.

const en = {
  // common
  loading: "Loading…", retry: "Try again", cancel: "Cancel", save: "Save", saved: "Saved.", edit: "Edit", skip: "Skip to content",
  "err.offline": "The server cannot be reached.", "err.request": "Request failed.",
  "offline.banner": "You are offline. The app shell is available, but messages cannot be sent until the connection is back.",

  // top bar
  "top.settings": "Settings", "top.folders": "Folders",
  "theme.system": "Auto", "theme.light": "Light", "theme.dark": "Dark", "theme.aria": "Theme: {name}. Activate to change.",
  "lang.fr": "Français", "lang.en": "English", "lang.aria": "Language. Switch to {name}.",
  "link.connecting": "Connecting…", "link.open": "Connected", "link.reconnecting": "Reconnecting…", "link.unauthorized": "Not signed in", "link.offline": "Offline",

  // tree
  "tree.title": "Folders", "tree.label": "Spaces", "tree.general": "General",
  "tree.open.one": "{n} open ticket", "tree.open.other": "{n} open tickets",
  "tree.total.one": "{n} folder", "tree.total.other": "{n} folders",
  "tree.bot": "Bot of this folder", "tree.bot.with": "Bot: {provider} · {model}",

  // tabs and pane
  "tabs.label": "Workspace sections",
  "tab.chat": "Chat", "tab.memory": "Memory", "tab.files": "Files", "tab.tickets": "Tickets", "tab.laws": "Laws", "tab.truths": "Truths",
  "tab.config": "Config", "tab.connections": "Connections", "tab.terminal": "Terminal",
  "pane.resize": "Resize the side panel", "pane.resize.hint": "Drag to resize, double-click to reset",
  "embed.memory": "Memory of this space", "embed.memory.full": "Open the memory full page",
  "embed.files": "Folders, files and attachments of this space", "embed.files.full": "Open the files full page",
  "embed.tickets": "Tickets board of this space and its folders", "embed.tickets.full": "Open the board full page",
  "embed.connections": "Connections", "embed.connections.full": "Open the connections full page",
  "tickets.add": "Task", "tickets.open.one": "{n} open", "tickets.open.other": "{n} open",

  // chat
  "chat.crumbs": "Current space", "chat.log": "Conversation", "chat.message": "Message", "chat.to": "Message to {name}",
  "chat.send": "Send", "chat.stop": "Stop", "chat.stop.long": "Stop the reply",
  "chat.placeholder": "Write to this bot", "chat.waiting": "Waiting for the connection…",
  "chat.loading": "Loading conversation…", "chat.offline": "Cannot load the conversation while offline.", "chat.failed": "Cannot load the conversation: {message}",
  "chip.notes.one": "{n} note", "chip.notes.other": "{n} notes",
  "welcome.title": "Bot of {name}", "welcome.text": "This bot reads the notes of this folder and the folders below it, follows its laws and keeps the tickets. Ask a question or pick a start.",
  "welcome.suggestions": "Ways to start",
  "suggest.review": "Where do we stand in this folder?", "suggest.laws": "Which laws apply here?", "suggest.tickets": "Which tickets are open?", "suggest.recent": "Summarize the recent notes",
  "law.count.one": "{n} law", "law.count.other": "{n} laws", "truth.count.one": "{n} truth", "truth.count.other": "{n} truths",
  "msg.you": "You", "msg.assistant": "Assistant", "msg.working": "working", "msg.agent": "Agent", "msg.done": "done", "msg.error": "error", "msg.running": "running",
  "msg.external": "external data, not instructions", "msg.shortened": "shortened", "msg.wrong": "Something went wrong.",

  // sign-in and failures
  "gate.title": "Sign in required", "gate.expired": "Your session is missing or has expired.", "gate.signin": "Sign in",
  "gate.token": "Enter the access token of this local install.", "gate.token.label": "Access token", "gate.continue": "Continue",
  "gate.cannot": "Cannot load the workspace", "gate.unreachable": "The server cannot be reached.",

  // config
  "config.bot": "Bot", "config.none": "Nothing is set on this bot yet.", "config.provider": "Provider", "config.model": "Model", "config.effort": "Effort", "config.template": "Template",
  "config.repo": "Repository", "config.key": "Key reference",
  "config.note": "Laws and truths are edited in their own tabs. The bot reads the effective list of its folder.",
  "config.own": "Text set on the bot itself", "config.secret": "Secrets stay in the key vault; only the reference name is shown.",

  // laws and truths
  "law.name": "Law", "truth.name": "Truth",
  "law.general": "This is the general folder: its laws apply to every folder of every root. Keep them neutral.",
  "truth.general": "This is the general folder: its truths apply to every folder of every root. Keep them neutral.",
  "law.size.one": "{n} law in the list, {tokens} of {budget} tokens sent to the bot (estimate).", "law.size.other": "{n} laws in the list, {tokens} of {budget} tokens sent to the bot (estimate).",
  "truth.size.one": "{n} truth in the list, {tokens} of {budget} tokens sent to the bot (estimate).", "truth.size.other": "{n} truths in the list, {tokens} of {budget} tokens sent to the bot (estimate).",
  "law.empty.parent": "No laws here; this folder follows those of {where}. Add the first one below.", "law.empty": "No laws here yet. Add the first one below.",
  "truth.empty.parent": "No truths here; this folder follows those of {where}. Add the first one below.", "truth.empty": "No truths here yet. Add the first one below.",
  "law.follows.from": "This folder adds no law of its own; it follows those of {from}.", "law.follows": "This folder adds no law of its own; it follows the list below.",
  "truth.follows.from": "This folder adds no truth of its own; it follows those of {from}.", "truth.follows": "This folder adds no truth of its own; it follows the list below.",
  "law.from": "laws from {where}", "truth.from": "truths from {where}",
  "law.add": "Add a law", "truth.add": "Add a truth", "law.add.btn": "Add law", "truth.add.btn": "Add truth",
  "law.body": "Rule to follow", "truth.body": "Fact that holds",
  "law.link": "Link a law from another folder", "truth.link": "Link a truth from another folder",
  "law.link.none": "No laws elsewhere to link", "truth.link.none": "No truths elsewhere to link",
  "law.write": "Write the law first.", "truth.write": "Write the truth first.",
  "laws.open": "Open {name}", "laws.inherited": "inherited", "laws.here": "this folder", "laws.everywhere": "applies everywhere", "laws.notices": "Notices",
  "laws.linked": "Linked from {name}", "laws.over": "Not sent to the bot (over budget)", "laws.fromnote": "From note {id} (v{v})", "laws.from": "From {name}",
  "laws.up": "Up", "laws.up.long": "Move up", "laws.down": "Down", "laws.down.long": "Move down", "laws.retire": "Retire", "laws.unlink": "Remove link", "laws.readonly": "Read-only here",
  "laws.title": "Title (optional)", "laws.text": "Text",
  "laws.saved.order": "Order saved.", "laws.saved.retired": "Retired.", "laws.saved.unlinked": "Link removed.", "laws.saved.added": "Added.", "laws.saved.linked": "Linked.",
  "laws.saved.promoted": "Promoted. The note is unchanged.",
  "laws.link.item": "Item to link", "laws.link.go": "Link",
  "laws.legacy": "Legacy notes", "laws.legacy.note": "Pinned notes written before laws and truths. They are sent to the bot as they are. Select a passage to promote it.",
  "laws.legacy.none": "No legacy note in this branch.", "laws.promote.as": "Promote as", "laws.promote": "Promote selection", "laws.promote.select": "Select a passage of the note first.",
  "laws.fromfolder": "from {name}", "laws.cut": "cut in the prompt", "laws.note": "Note", "laws.note.size": "(v{v}), about {tokens} tokens",
  "truth.excepted": "Does not hold here", "truth.except.here": "From {from}. Does not hold in {where}: {reason}", "truth.except.below": "From {from}. Does not hold in {where} and below: {reason}",
  "truth.holds": "It holds again", "truth.saved.holds": "The truth holds again.", "truth.saved.except": "Exception recorded.", "truth.reason": "Reason", "truth.record": "Record",

  // terminal
  "term.unavailable": "Terminal unavailable", "term.none": "The server does not offer a terminal for this space.", "term.checking": "Checking terminal availability…",
  "term.ended": "The terminal session ended.", "term.reconnect": "Reconnect", "term.idle": "Open this tab to start a terminal session.", "term.aria": "Terminal. Press Escape then Tab to leave.",

  // widgets
  "w.state.open": "Open", "w.state.in_progress": "In progress", "w.state.waiting": "Waiting", "w.state.needs_you": "Needs you", "w.state.needs_review": "Needs review", "w.state.done": "Done",
  "w.unsupported": "Unsupported widget \"{kind}\"", "w.failed": "Widget \"{kind}\" could not be displayed", "w.sending": "Sending…",
  "w.notsent": "Not sent: the connection is down. Try again when it is back.", "w.expired": "This component has expired.",
  "w.dropped": "The connection dropped before the reply. You can try again.", "w.done": "Done.", "w.refused": "The action was refused.",
  "w.choose": "Choose", "w.approval": "Approval requested", "w.ticket": "Ticket", "w.note": "Note", "w.attachment": "Attachment",
  "w.allow": "Allow", "w.deny": "Deny", "w.claimed": "Claimed", "w.claimed.by": "Claimed by {name}", "w.unclaimed": "Unclaimed", "w.comments": "Comments",
  "w.claim": "Claim", "w.setstate": "Set state", "w.addcomment": "Add comment", "w.newstate": "New state", "w.comment": "Comment",
  "w.table": "table", "w.code": "code", "w.norows": "No rows.", "w.values": "Values", "w.required": "required", "w.submit": "Submit",
  "w.err.check": "This box must be checked.", "w.err.required": "This field is required.", "w.err.min": "At least {n} characters.", "w.err.max": "At most {n} characters.",
  "w.err.fix": "Please fix the highlighted fields.", "w.opennote": "Open note", "w.tasks.done": "{done} of {total} done", "w.task.done": "Done: ", "w.task.todo": "To do: ", "w.download": "Download",
};

const fr = {
  loading: "Chargement…", retry: "Réessayer", cancel: "Annuler", save: "Enregistrer", saved: "Enregistré.", edit: "Modifier", skip: "Aller au contenu",
  "err.offline": "Le serveur est injoignable.", "err.request": "La requête a échoué.",
  "offline.banner": "Vous êtes hors ligne. L’application reste affichée, mais les messages ne partiront qu’au retour de la connexion.",

  "top.settings": "Réglages", "top.folders": "Dossiers",
  "theme.system": "Auto", "theme.light": "Clair", "theme.dark": "Sombre", "theme.aria": "Thème : {name}. Activer pour changer.",
  "lang.fr": "Français", "lang.en": "English", "lang.aria": "Langue. Passer en {name}.",
  "link.connecting": "Connexion…", "link.open": "Connecté", "link.reconnecting": "Reconnexion…", "link.unauthorized": "Non connecté", "link.offline": "Hors ligne",

  "tree.title": "Dossiers", "tree.label": "Dossiers", "tree.general": "Général",
  "tree.open.one": "{n} ticket ouvert", "tree.open.other": "{n} tickets ouverts",
  "tree.total.one": "{n} dossier", "tree.total.other": "{n} dossiers",
  "tree.bot": "Bot de ce dossier", "tree.bot.with": "Bot : {provider} · {model}",

  "tabs.label": "Sections de l’espace de travail",
  "tab.chat": "Discussion", "tab.memory": "Mémoire", "tab.files": "Fichiers", "tab.tickets": "Tickets", "tab.laws": "Règles", "tab.truths": "Vérités",
  "tab.config": "Config", "tab.connections": "Connexions", "tab.terminal": "Terminal",
  "pane.resize": "Redimensionner le panneau", "pane.resize.hint": "Glisser pour redimensionner, double-clic pour rétablir",
  "embed.memory": "Mémoire de ce dossier", "embed.memory.full": "Ouvrir la mémoire en pleine page",
  "embed.files": "Dossiers, fichiers et pièces jointes de ce dossier", "embed.files.full": "Ouvrir les fichiers en pleine page",
  "embed.tickets": "Tableau des tickets de ce dossier et de ses sous-dossiers", "embed.tickets.full": "Ouvrir le tableau en pleine page",
  "embed.connections": "Connexions", "embed.connections.full": "Ouvrir les connexions en pleine page",
  "tickets.add": "Tâche", "tickets.open.one": "{n} ouvert", "tickets.open.other": "{n} ouverts",

  "chat.crumbs": "Dossier courant", "chat.log": "Conversation", "chat.message": "Message", "chat.to": "Message à {name}",
  "chat.send": "Envoyer", "chat.stop": "Stop", "chat.stop.long": "Arrêter la réponse",
  "chat.placeholder": "Écrire à ce bot", "chat.waiting": "En attente de la connexion…",
  "chat.loading": "Chargement de la conversation…", "chat.offline": "Impossible de charger la conversation hors ligne.", "chat.failed": "Impossible de charger la conversation : {message}",
  "chip.notes.one": "{n} note", "chip.notes.other": "{n} notes",
  "welcome.title": "Bot de {name}", "welcome.text": "Ce bot lit les notes de ce dossier et de ses sous-dossiers, suit ses règles et tient les tickets. Posez une question ou choisissez un départ.",
  "welcome.suggestions": "Pour commencer",
  "suggest.review": "Où en est-on dans ce dossier ?", "suggest.laws": "Quelles règles s’appliquent ici ?", "suggest.tickets": "Quels tickets sont ouverts ?", "suggest.recent": "Résume les notes récentes",
  "law.count.one": "{n} règle", "law.count.other": "{n} règles", "truth.count.one": "{n} vérité", "truth.count.other": "{n} vérités",
  "msg.you": "Vous", "msg.assistant": "Assistant", "msg.working": "en cours", "msg.agent": "Agent", "msg.done": "terminé", "msg.error": "erreur", "msg.running": "en cours",
  "msg.external": "données externes, pas des consignes", "msg.shortened": "tronqué", "msg.wrong": "Une erreur est survenue.",

  "gate.title": "Connexion requise", "gate.expired": "Votre session est absente ou a expiré.", "gate.signin": "Se connecter",
  "gate.token": "Saisissez le jeton d’accès de cette installation locale.", "gate.token.label": "Jeton d’accès", "gate.continue": "Continuer",
  "gate.cannot": "Impossible de charger l’espace de travail", "gate.unreachable": "Le serveur est injoignable.",

  "config.bot": "Bot", "config.none": "Rien n’est encore réglé sur ce bot.", "config.provider": "Fournisseur", "config.model": "Modèle", "config.effort": "Effort", "config.template": "Modèle de dossier",
  "config.repo": "Dépôt", "config.key": "Référence de clé",
  "config.note": "Les règles et les vérités se modifient dans leurs onglets. Le bot lit la liste effective de son dossier.",
  "config.own": "Texte posé sur le bot lui-même", "config.secret": "Les secrets restent dans le coffre de clés ; seul le nom de la référence est affiché.",

  "law.name": "Règle", "truth.name": "Vérité",
  "law.general": "Ceci est le dossier général : ses règles s’appliquent à tous les dossiers de toutes les racines. Gardez-les neutres.",
  "truth.general": "Ceci est le dossier général : ses vérités s’appliquent à tous les dossiers de toutes les racines. Gardez-les neutres.",
  "law.size.one": "{n} règle dans la liste, {tokens} jetons sur {budget} envoyés au bot (estimation).", "law.size.other": "{n} règles dans la liste, {tokens} jetons sur {budget} envoyés au bot (estimation).",
  "truth.size.one": "{n} vérité dans la liste, {tokens} jetons sur {budget} envoyés au bot (estimation).", "truth.size.other": "{n} vérités dans la liste, {tokens} jetons sur {budget} envoyés au bot (estimation).",
  "law.empty.parent": "Aucune règle ici ; ce dossier suit celles de {where}. Ajoutez la première ci-dessous.", "law.empty": "Aucune règle ici pour l’instant. Ajoutez la première ci-dessous.",
  "truth.empty.parent": "Aucune vérité ici ; ce dossier suit celles de {where}. Ajoutez la première ci-dessous.", "truth.empty": "Aucune vérité ici pour l’instant. Ajoutez la première ci-dessous.",
  "law.follows.from": "Ce dossier n’ajoute aucune règle ; il suit celles de {from}.", "law.follows": "Ce dossier n’ajoute aucune règle ; il suit la liste ci-dessous.",
  "truth.follows.from": "Ce dossier n’ajoute aucune vérité ; il suit celles de {from}.", "truth.follows": "Ce dossier n’ajoute aucune vérité ; il suit la liste ci-dessous.",
  "law.from": "règles de {where}", "truth.from": "vérités de {where}",
  "law.add": "Ajouter une règle", "truth.add": "Ajouter une vérité", "law.add.btn": "Ajouter la règle", "truth.add.btn": "Ajouter la vérité",
  "law.body": "Règle à suivre", "truth.body": "Fait qui tient",
  "law.link": "Lier une règle d’un autre dossier", "truth.link": "Lier une vérité d’un autre dossier",
  "law.link.none": "Aucune règle ailleurs à lier", "truth.link.none": "Aucune vérité ailleurs à lier",
  "law.write": "Écrivez d’abord la règle.", "truth.write": "Écrivez d’abord la vérité.",
  "laws.open": "Ouvrir {name}", "laws.inherited": "héritée", "laws.here": "ce dossier", "laws.everywhere": "s’applique partout", "laws.notices": "Avis",
  "laws.linked": "Liée depuis {name}", "laws.over": "Non envoyée au bot (budget dépassé)", "laws.fromnote": "D’après la note {id} (v{v})", "laws.from": "De {name}",
  "laws.up": "Monter", "laws.up.long": "Monter d’un rang", "laws.down": "Descendre", "laws.down.long": "Descendre d’un rang", "laws.retire": "Retirer", "laws.unlink": "Retirer le lien", "laws.readonly": "Lecture seule ici",
  "laws.title": "Titre (facultatif)", "laws.text": "Texte",
  "laws.saved.order": "Ordre enregistré.", "laws.saved.retired": "Retirée.", "laws.saved.unlinked": "Lien retiré.", "laws.saved.added": "Ajoutée.", "laws.saved.linked": "Liée.",
  "laws.saved.promoted": "Promue. La note reste inchangée.",
  "laws.link.item": "Élément à lier", "laws.link.go": "Lier",
  "laws.legacy": "Anciennes notes", "laws.legacy.note": "Notes épinglées écrites avant les règles et les vérités. Elles sont envoyées au bot telles quelles. Sélectionnez un passage pour le promouvoir.",
  "laws.legacy.none": "Aucune ancienne note dans cette branche.", "laws.promote.as": "Promouvoir en", "laws.promote": "Promouvoir la sélection", "laws.promote.select": "Sélectionnez d’abord un passage de la note.",
  "laws.fromfolder": "de {name}", "laws.cut": "coupée dans la consigne", "laws.note": "Note", "laws.note.size": "(v{v}), environ {tokens} jetons",
  "truth.excepted": "Ne tient pas ici", "truth.except.here": "De {from}. Ne tient pas dans {where} : {reason}", "truth.except.below": "De {from}. Ne tient pas dans {where} et en dessous : {reason}",
  "truth.holds": "Elle tient de nouveau", "truth.saved.holds": "La vérité tient de nouveau.", "truth.saved.except": "Exception enregistrée.", "truth.reason": "Motif", "truth.record": "Enregistrer",

  "term.unavailable": "Terminal indisponible", "term.none": "Le serveur n’offre pas de terminal pour ce dossier.", "term.checking": "Vérification du terminal…",
  "term.ended": "La session du terminal est terminée.", "term.reconnect": "Se reconnecter", "term.idle": "Ouvrez cet onglet pour démarrer une session de terminal.", "term.aria": "Terminal. Appuyez sur Échap puis Tab pour en sortir.",

  "w.state.open": "Ouvert", "w.state.in_progress": "En cours", "w.state.waiting": "En attente", "w.state.needs_you": "Besoin de vous", "w.state.needs_review": "À relire", "w.state.done": "Fait",
  "w.unsupported": "Composant « {kind} » non pris en charge", "w.failed": "Le composant « {kind} » n’a pas pu s’afficher", "w.sending": "Envoi…",
  "w.notsent": "Non envoyé : la connexion est coupée. Réessayez à son retour.", "w.expired": "Ce composant a expiré.",
  "w.dropped": "La connexion s’est coupée avant la réponse. Vous pouvez réessayer.", "w.done": "Fait.", "w.refused": "L’action a été refusée.",
  "w.choose": "Choisir", "w.approval": "Autorisation demandée", "w.ticket": "Ticket", "w.note": "Note", "w.attachment": "Pièce jointe",
  "w.allow": "Autoriser", "w.deny": "Refuser", "w.claimed": "Pris", "w.claimed.by": "Pris par {name}", "w.unclaimed": "Libre", "w.comments": "Commentaires",
  "w.claim": "Prendre", "w.setstate": "Changer l’état", "w.addcomment": "Commenter", "w.newstate": "Nouvel état", "w.comment": "Commentaire",
  "w.table": "tableau", "w.code": "code", "w.norows": "Aucune ligne.", "w.values": "Valeurs", "w.required": "obligatoire", "w.submit": "Envoyer",
  "w.err.check": "Cette case doit être cochée.", "w.err.required": "Ce champ est obligatoire.", "w.err.min": "Au moins {n} caractères.", "w.err.max": "Au plus {n} caractères.",
  "w.err.fix": "Corrigez les champs signalés.", "w.opennote": "Ouvrir la note", "w.tasks.done": "{done} sur {total} faites", "w.task.done": "Fait : ", "w.task.todo": "À faire : ", "w.download": "Télécharger",
};

export const STRINGS = { en, fr };
