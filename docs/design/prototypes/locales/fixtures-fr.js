/* Realistic French sample data for the prototype. Synthetic: no real notes. */
(function () {
  // [id, name, icon, children, options]
  const T = [
    ['perso', 'Perso', 'user', [
      ['house', 'Foyer', 'home', [['ha', 'Home Assistant', 'bolt', [['auto', 'Automatisations', 'folder', [['volets', 'Volets', 'folder', null, { notes: 14 }]], { notes: 40 }]], { notes: 212 }], ['3d', 'Impression 3D', 'cube', null, { notes: 64 }], ['voitures', 'Voitures', 'car', null, { notes: 31 }]], { notes: 148, todo: 'native' }],
      ['health', 'Bien-être', 'heart', [['coach', 'Coach', 'flame', null, { notes: 420 }], ['medecin', 'Médecin', 'steth', null, { notes: 57 }], ['archive', 'Archive', 'folder', null, { notes: 1380 }]], { notes: 96 }],
      ['finances', 'Finances', 'coins', [['admin', 'Administratif', 'brief', [['impots', 'Impôts', 'folder', null, { notes: 58 }]], { notes: 240 }]], { notes: 88 }],
      ['dev', 'Développement', 'code', [
        ['scribe', 'Scribe', 'db', [
          ['interface', 'Interface', 'folder', [['maquettes', 'Maquettes', 'folder', [['maquettes-tel', 'Version téléphone, essais de la barre du bas et des gestes', 'folder', null, { notes: 9 }]], { notes: 31 }]], { notes: 64 }],
          ['serveur', 'Serveur', 'folder', [['api', 'API', 'folder', null, { notes: 48 }]], { notes: 80 }],
          ['docs', 'Documentation', 'folder', null, { notes: 36 }]
        ], { dev: true, todo: 'git', notes: 530, state: 'approve', repo: 'scribe-org/scribe' }],
        ['projb', 'Projet B', 'leaf', null, { dev: true, todo: 'git', notes: 118, repo: 'owner/projb' }],
        ['projc', 'Projet C', 'music', null, { dev: true, todo: 'git', notes: 76, repo: 'owner/projc' }],
        ['projd', 'Projet D', 'flag', null, { dev: true, todo: 'git', notes: 142, state: 'work', repo: 'owner/projd' }],
        ['garage', 'Garage', 'wrench', null, { dev: true, todo: 'git', notes: 203, repo: 'owner/garage' }],
        ['vitrine', 'Vitrine', 'globe', null, { dev: true, todo: 'git', notes: 41, repo: 'owner/vitrine' }],
        ['entrainement', 'Entraînement', 'flame', null, { dev: true, todo: 'git', notes: 67, repo: 'owner/entrainement' }],
        ['proje', 'Projet E', 'heart', null, { dev: true, todo: 'git', notes: 95, repo: 'owner/proje', conn: 'missing' }]
      ], { notes: 36 }],
      ['loisirs', 'Loisirs', 'camera', null, { notes: 122 }],
      ['proches', 'Proches', 'users', null, { notes: 310 }],
      ['projets', 'Projets', 'flag', null, { notes: 54, todo: 'native' }],
      ['philo', 'Philosophie', 'book', null, { notes: 389 }],
      ['entreprise', 'Ma petite entreprise', 'brief', null, { notes: 73, todo: 'native' }]
    ], { notes: 12 }],
    ['travail', 'Travail', 'brief', [
      ['acmecare', 'acme.care', 'heart', [
        ['acore', 'acme.core', 'code', null, { dev: true, todo: 'git', notes: 160, repo: 'acme/core' }],
        ['adex', 'acme.dex', 'code', null, { dev: true, todo: 'git', notes: 98, repo: 'acme/dex', state: 'stuck' }],
        ['aflow', 'acme.flow', 'code', null, { dev: true, todo: 'git', notes: 52, repo: 'acme/flow' }],
        ['aform', 'acme.form', 'code', null, { dev: true, todo: 'git', notes: 44, repo: 'acme/form' }]
      ], { notes: 61 }],
      ['corpb', 'Entreprise B', 'leaf', [
        ['comex', 'COMEX', 'users', null, { notes: 83 }], ['dpo', 'DPO', 'shield', null, { notes: 112 }], ['info', 'Informatique', 'laptop', null, { notes: 205 }], ['rpsdu', 'RPS-DU', 'steth', null, { notes: 147 }], ['wiki', 'Wiki', 'book', null, { notes: 366 }]
      ], { notes: 40 }],
      ['pilotage', 'Pilotage', 'chart', null, { notes: 70 }],
      ['pompiers', 'Pompiers', 'flame', null, { notes: 215 }],
      ['infirmier', 'Infirmier', 'steth', null, { notes: 640 }],
      ['cursus', 'Cursus', 'cap', null, { notes: 130, state: 'paused' }]
    ], { notes: 9 }],
    ['assistants', 'Assistants', 'sparkle', [
      ['cadre', 'Cadre des bots', 'shield', null, { notes: 28 }],
      ['inbox', 'Boîte de réception', 'mail', null, { notes: 14, state: 'approve' }],
      ['journal', 'Journal', 'book', null, { notes: 8800 }],
      ['reunions', 'Réunions', 'cal', null, { notes: 312 }]
    ], { notes: 6, general: true }]
  ];
  const folders = {}; const order = [];
  function walk(list, parent, depth) {
    list.forEach(function (n) {
      const o = n[4] || {};
      const f = { id: n[0], name: n[1], icon: n[2], parent: parent, depth: depth, kids: [], notes: o.notes || 0, dev: !!o.dev, todo: o.todo || 'none', state: o.state || 'idle', repo: o.repo || null, conn: o.conn || 'ok', general: !!o.general };
      folders[f.id] = f; order.push(f.id);
      if (parent) folders[parent].kids.push(f.id);
      if (n[3]) walk(n[3], f.id, depth + 1);
    });
  }
  walk(T, null, 0);

  // laws and truths: own lines per folder. At most 20 words each.
  const laws = {
    assistants: ['Réponds en français, avec des phrases courtes.', 'Ne supprime jamais une note sans me le demander.', 'Cite la note d’où vient chaque fait.', 'Pose une question quand tu hésites, n’invente pas.', 'Une chose faite une seule fois est une tâche, jamais une loi.', 'Demande avant d’écrire en dehors de ton dossier.'],
    perso: ['Ne mélange jamais le perso et le travail dans une réponse.', 'Les montants sont en euros, avec la date.'],
    dev: ['Écris le code et les messages de commit en anglais.', 'Teste avant de dire que c’est terminé.', 'Ne pousse jamais sur la branche principale.'],
    scribe: ['Chaque changement de l’API passe par un ticket.', 'Les secrets ne sont jamais écrits dans une note.', 'Le français reste dans les fichiers de langue.'],
    house: ['Le chauffage ne se force jamais au changement de saison.', 'Pour un volet, passe toujours par le script prévu.'],
    sante: ['Rien de ce dossier ne sort vers un autre dossier.'],
    travail: ['Écris de façon sobre et professionnelle.'],
    corpb: ['Cite la source officielle pour toute règle de droit du travail.']
  };
  const truths = {
    assistants: ['Je suis infirmier de formation et chef de produit.', 'Je travaille sur téléphone et sur ordinateur.', 'Je préfère les réponses courtes, le détail ensuite.'],
    perso: ['Le foyer compte quatre personnes.'],
    dev: ['Les dépôts sont sur GitHub, sous un seul compte.', 'Le serveur de la house héberge Scribe.'],
    scribe: ['Scribe garde la mémoire en SQLite, dans un seul fichier.', 'Les assistants lisent la mémoire par MCP.'],
    house: ['La domotique tourne sous Home Assistant.', 'Le chauffage est une pompe à chaleur.'],
    corpb: ['Entreprise B est une société de services sociaux et médicaux.']
  };
  // legacy long notes waiting in the "to sort" area, per folder
  const legacy = {
    scribe: [
      { id: 'l1', title: 'Décision du 12 novembre : on garde un seul fichier SQLite par compte et on ne partage jamais les bases entre comptes, même pour les tests de charge.', kind: 'law' },
      { id: 'l2', title: 'Penser à renouveler le certificat avant le 15 janvier', kind: 'todo', dated: true },
      { id: 'l3', title: 'Le serveur écoute en local sur le port 8791 et le reste passe par le tunnel', kind: 'truth' },
      { id: 'l4', title: 'Compte rendu de la réunion produit : plusieurs idées autour des dossiers, de la navigation et du téléphone, à reprendre une par une avant la prochaine version.', kind: 'note' },
      { id: 'l5', title: 'Migrer les anciennes tâches une fois la version deux publiée', kind: 'todo', dated: true }
    ],
    house: [
      { id: 'm1', title: 'La chaudière est révisée chaque année en octobre par le même artisan', kind: 'truth' },
      { id: 'm2', title: 'Ne jamais couper l’alimentation de la passerelle domotique', kind: 'law' }
    ]
  };

  // tasks. state: todo | doing | blocked | done
  const LONG = 'Importé depuis l’ancien tableau : il faudrait reprendre toute la page de réglages pour que les comptes, les clés, les harnais et les serveurs MCP tiennent dans une seule colonne lisible, puis vérifier que le téléphone, la tablette et l’ordinateur donnent exactement le même résultat, sans aucun défilement horizontal, ni texte coupé, ni bouton hors de l’écran.';
  const BLOCK = 'En attente de la réponse du fournisseur : le compte est limité à une seule session et la clé de test a expiré le mois dernier. Il faut obtenir une nouvelle clé avant de relancer la recette, puis refaire les trois scénarios de connexion sur téléphone et sur ordinateur et noter les écarts.';
  const URLT = 'https://exemple.test/une/adresse/très/longue/sans/aucune/espace/qui/déborde/souvent/dans/les/tableaux/et/les/cartes?paramètre=valeur&autre=encore-une-valeur-interminable';
  const tasksGit = [
    [412, 'Barre latérale : glisser-déposer des dossiers', 'doing', 'P1', 'v2.1', 'WF', 4],
    [409, 'Page Connexions : carte des sources et des clients', 'doing', 'P1', 'v2.1', 'WF', 2],
    [408, 'Onglet Lois : section héritée repliable', 'todo', 'P2', 'v2.1', '', 0],
    [405, 'Boîte d’approbation : valider plusieurs écritures d’un coup', 'todo', 'P1', 'v2.1', '', 1],
    [401, LONG, 'todo', 'P2', 'v2.2', '', 0],
    [399, 'Dictée vocale dans le champ de message', 'todo', 'P3', 'v2.2', '', 0],
    [397, 'Installer un harnais depuis l’interface', 'blocked', 'P1', 'v2.1', 'WF', 5, BLOCK],
    [395, 'Notifications push pour les validations en attente', 'todo', 'P2', 'v2.2', '', 0],
    [392, 'Fichiers : limiter la vue au dossier courant', 'done', 'P1', 'v2.1', 'WF', 3],
    [390, 'Barre de navigation du téléphone', 'doing', 'P2', 'v2.1', '', 1],
    [388, URLT, 'todo', 'P3', 'Plus tard', '', 0],
    [385, 'Vue Todo : colonnes par jalon ou par état', 'done', 'P2', 'v2.1', 'WF', 0],
    [381, 'Thème sombre : vérifier les contrastes', 'done', 'P2', 'v2.1', '', 2],
    [379, 'Choisir une icône pour un dossier', 'done', 'P3', 'v2.1', '', 0],
    [377, 'Recherche globale avec filtre par dossier', 'todo', 'P2', 'v2.2', '', 0],
    [374, 'Compte Claude : connexion guidée', 'blocked', 'P2', 'v2.2', '', 1, 'Attend le retour du support sur la limite de sessions.'],
    [371, 'Gabarit de ticket pour les bots', 'done', 'P3', 'v2.1', '', 0],
    [368, 'Mode hors ligne : cache des derniers dossiers lus', 'todo', 'P2', 'v2.2', '', 0],
    [366, 'Tri des anciennes notes : promouvoir en loi ou en vérité', 'doing', 'P1', 'v2.1', 'WF', 6],
    [362, 'Documentation : page de démarrage', 'todo', 'P3', 'Plus tard', '', 0]
  ];
  const tasksNative = [
    ['n1', 'Appeler l’artisan pour la révision de la chaudière', 'todo', 'P2', '', 'WF', 0],
    ['n2', 'Racheter des filaments noirs', 'todo', 'P3', '', '', 0],
    ['n3', 'Renouveler l’assurance de la voiture', 'doing', 'P1', '', 'WF', 1],
    ['n4', 'Trier les photos de l’été', 'todo', 'P3', '', '', 0],
    ['n5', 'Prendre rendez-vous chez le dentiste', 'blocked', 'P2', '', 'WF', 1, 'Le cabinet ne répond pas avant lundi.'],
    ['n6', 'Payer la taxe d’habitation', 'done', 'P1', '', 'WF', 0],
    ['n7', 'Réparer la poignée du garage', 'done', 'P3', '', '', 0],
    ['n8', LONG, 'todo', 'P2', '', '', 0]
  ];
  function mk(arr) { return arr.map(function (a) { return { id: a[0], title: a[1], state: a[2], pri: a[3], milestone: a[4], who: a[5], comments: a[6], reason: a[7] || '' }; }); }

  // code map of a linked repository (synthetic structure, line counts)
  const codemap = [
    { n: 'server', c: 41200, k: [{ n: 'bots', c: 14800 }, { n: 'site', c: 9300 }, { n: 'mcp', c: 7100 }, { n: 'memory', c: 6400 }, { n: 'auth', c: 3600 }] },
    { n: 'app', c: 18800, k: [{ n: 'views', c: 9800 }, { n: 'chat', c: 5200 }, { n: 'state', c: 3800 }] },
    { n: 'tests', c: 12900, k: [{ n: 'e2e', c: 7000 }, { n: 'unit', c: 5900 }] },
    { n: 'docs', c: 4200, k: [] },
    { n: 'scripts', c: 2100, k: [] }
  ];

  const files = {
    scribe: [
      { n: 'architecture.pdf', t: 'pdf', s: '1,2 Mo', d: '12 déc.' }, { n: 'maquette-v2.png', t: 'png', s: '860 Ko', d: '10 déc.' }, { n: 'retours-testeurs.csv', t: 'csv', s: '34 Ko', d: '8 déc.' },
      { n: 'schema-base.sql', t: 'sql', s: '12 Ko', d: '2 déc.' }, { n: 'export-complet-2026-11-28-avec-un-nom-vraiment-trop-long-pour-tenir-sur-une-ligne-de-liste.zip', t: 'zip', s: '48 Mo', d: '28 nov.' }
    ],
    house: [], projets: [{ n: 'facture-chaudiere.pdf', t: 'pdf', s: '210 Ko', d: '3 nov.' }, { n: 'plan-garage.png', t: 'png', s: '1,4 Mo', d: '21 oct.' }]
  };
  const notes = {
    scribe: [
      { t: 'Cadrage de la version 2 : dossiers, bots et connexions', d: 'Aujourd’hui', tag: 'Décision' },
      { t: 'Comment les lois sont héritées d’un dossier à ses enfants', d: 'Hier', tag: 'Spécification' },
      { t: 'Idées en vrac pour la navigation sur téléphone et pour les gestes de la barre du bas', d: '27 déc.', tag: '' },
      { t: 'Procédure de sauvegarde et de restauration du fichier de mémoire', d: '22 déc.', tag: 'Procédure' },
      { t: 'Retour d’essai : le tableau de tâches est illisible quand le titre est trop long', d: '19 déc.', tag: 'Retour' },
      { t: LONG, d: '14 déc.', tag: 'Import' }
    ],
    house: [], default: [
      { t: 'Contacts utiles et numéros d’urgence', d: '2 déc.', tag: '' }, { t: 'Calendrier de l’année', d: '30 nov.', tag: '' }, { t: 'Liste des abonnements', d: '17 nov.', tag: 'Liste' }
    ]
  };

  const sources = [
    { id: 'mail', name: 'Courrier', sub: 'mailbox.example', icon: 'mail', status: 'ok', tools: 9, kind: 'MCP' },
    { id: 'ha', name: 'Home Assistant', sub: 'home.example', icon: 'home', status: 'ok', tools: 14, kind: 'MCP' },
    { id: 'github', name: 'GitHub', sub: '3 dépôts', icon: 'github', status: 'ok', tools: 26, kind: 'MCP officiel' },
    { id: 'cal', name: 'Agenda', sub: 'CalDAV', icon: 'cal', status: 'warn', tools: 5, kind: 'MCP' },
    { id: 'browser', name: 'Navigateur', sub: 'Bac à sable isolé', icon: 'globe', status: 'ok', tools: 6, kind: 'Navigateur sans interface' },
    { id: 'files', name: 'Fichiers du Mac', sub: 'via tunnel', icon: 'laptop', status: 'danger', tools: 4, kind: 'MCP local' }
  ];
  const clients = [
    { id: 'cc', name: 'Claude Code', sub: 'ordinateur de bureau', icon: 'terminal', status: 'ok', reach: ['mail', 'github', 'files'] },
    { id: 'cd', name: 'Claude Desktop', sub: 'Mac', icon: 'laptop', status: 'ok', reach: ['mail', 'cal'] },
    { id: 'oc', name: 'OpenCode', sub: 'serveur', icon: 'code', status: 'ok', reach: ['github', 'ha'] },
    { id: 'iph', name: 'iPhone', sub: 'application installée', icon: 'phone', status: 'ok', reach: ['cal'] }
  ];
  const harnesses = [
    { id: 'pi', name: 'pi', ver: '0.9.2', inst: true, desc: 'Léger, rapide, sans compte obligatoire.' },
    { id: 'opencode', name: 'OpenCode', ver: '1.4.0', inst: true, desc: 'Plusieurs modèles, une clé suffit.' },
    { id: 'claude', name: 'Claude Code', ver: '', inst: false, desc: 'Connexion avec un abonnement Claude.' },
    { id: 'codex', name: 'Codex', ver: '', inst: false, desc: 'Connexion avec un compte compatible.' }
  ];
  const accounts = [
    { id: 'ocgo', name: 'OpenCode Go', kind: 'Clé', mask: 'oc-••••••••7f3a', harness: 'opencode', used: 3, status: 'ok' },
    { id: 'claude', name: 'Abonnement Claude', kind: 'Connexion', mask: 'Connecté il y a 2 jours', harness: 'claude', used: 0, status: 'warn' }
  ];
  const approvals = [
    { id: 'a1', folder: 'scribe', title: 'Écrire 2 lois et 1 note', sub: 'Après la discussion sur l’héritage', age: '12 min' },
    { id: 'a2', folder: 'inbox', title: 'Classer 5 éléments reçus', sub: 'Mails et photos de la journée', age: '1 h' },
    { id: 'a3', folder: 'projd', title: 'Fermer 3 tâches terminées', sub: 'Après la dernière livraison', age: 'hier' }
  ];
  const activity = [
    { folder: 'projd', t: 'Livraison préparée, 3 tâches à fermer', age: '1 h' },
    { folder: 'adex', t: 'Compte rendu de la réunion ajouté', age: '3 h' },
    { folder: 'house', t: 'Rien à signaler depuis hier', age: '8 h' },
    { folder: 'journal', t: 'Note du jour créée', age: '9 h' }
  ];
  const custom = { health: [{ id: 'sj', name: 'Journal santé', icon: 'chart', tpl: 'dashboard' }] };
  const profiles = [{ id: 'p1', name: 'Portail professionnel', site: 'portail.example', age: 'Connecté il y a 3 jours' }];
  const browser = { scribe: { on: true, mode: 'only', domains: ['github.com', 'docs.rs'], session: 'isolated' } };

  // assistants that can be assigned: a program (harness) plus an account, and the models it offers
  const assistants = [
    { id: 'pi-ocgo', label: 'pi · OpenCode Go', h: 'pi', a: 'OpenCode Go', models: ['GLM-5', 'Qwen 3'], from: 'base' },
    { id: 'sonnet', label: 'Claude Sonnet', h: 'Claude Code', a: 'Abonnement Claude', models: ['Claude Sonnet'], from: 'base' },
    { id: 'opus', label: 'Claude Opus', h: 'Claude Code', a: 'Abonnement Claude', models: ['Claude Opus'], from: 'base' },
    { id: 'mistral', label: 'Mistral', h: 'OpenCode', a: 'Mistral', models: ['Mistral Large', 'Codestral'], from: 'import' },
    { id: 'claude-api', label: 'Claude (clé API)', h: 'Claude Code', a: 'Clé API Claude', models: ['Claude Sonnet', 'Claude Haiku'], from: 'import' },
    { id: 'gemini', label: 'Gemini', h: 'OpenCode', a: 'Compte Gemini', models: ['Gemini Pro', 'Gemini Flash'], from: 'import' }
  ];
  const eng = { perso: { as: 'pi-ocgo', m: 'GLM-5', e: 'mid' }, travail: { as: 'sonnet', m: 'Claude Sonnet', e: 'mid' }, assistants: { as: 'pi-ocgo', m: 'GLM-5', e: 'low' } };
  const bud = { perso: { day: 3 }, travail: { day: 6 }, assistants: { day: 2 } };
  const own = { browser: { scribe: 1 }, mcp: { perso: 1, travail: 1 }, todo: { scribe: 1, projets: 1 } };
  const detected = [
    { id: 'd1', name: 'OpenCode Go', kind: 'key', models: ['GLM-5', 'Qwen 3'], to: 'base' },
    { id: 'd2', name: 'Mistral', kind: 'key', models: ['Mistral Large', 'Codestral'], to: 'mistral' },
    { id: 'd3', name: 'Claude, abonnement personnel', kind: 'sub', models: ['Claude Sonnet', 'Claude Opus'], to: 'base' },
    { id: 'd4', name: 'Claude, abonnement professionnel', kind: 'sub', models: ['Claude Sonnet'], to: 'sub2' },
    { id: 'd5', name: 'Claude, clé API', kind: 'key', models: ['Claude Sonnet', 'Claude Haiku'], to: 'claude-api' },
    { id: 'd6', name: 'Compte Gemini', kind: 'sub', models: ['Gemini Pro', 'Gemini Flash'], to: 'gemini' }
  ];
  const goals = [
    { id: 'g1', t: 'La version 2.1 sort avant la fin de janvier.', st: 'running', tasks: [['scribe', 'Fermer les tâches de la version 2.1'], ['projd', 'Préparer la livraison'], ['docs', 'Mettre la documentation à jour']] },
    { id: 'g2', t: 'Mes impôts sont prêts avant mars.', st: 'proposed', tasks: [['impots', 'Rassembler les justificatifs'], ['admin', 'Classer les relevés de l’année']] },
    { id: 'g3', t: 'Le suivi de la forme tient sur une seule page.', st: 'blocked', tasks: [['health', 'Construire le tableau de bord']] },
    { id: 'g4', t: 'Les mails de la semaine sont rangés chaque dimanche.', st: 'done', tasks: [['inbox', 'Ranger la boîte de réception']] }
  ];
  window.FIX = { assistants: assistants, eng: eng, bud: bud, own: own, detected: detected, goals: goals, imported: false, profiles: profiles, browser: browser, custom: custom, folders: folders, order: order, roots: ['perso', 'travail', 'assistants'], laws: laws, truths: truths, legacy: legacy, tasksGit: mk(tasksGit), tasksNative: mk(tasksNative), codemap: codemap, files: files, notes: notes, sources: sources, clients: clients, harnesses: harnesses, accounts: accounts, approvals: approvals, activity: activity, LONG: LONG, URLT: URLT, BLOCK: BLOCK };
})();
