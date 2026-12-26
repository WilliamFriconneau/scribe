// Visionneuse STL et 3MF de la page d'un fichier : WebGL seul, un seul fichier chargé, rien d'extérieur.
(() => {
  const root = document.querySelector("[data-stl]");
  if (!root) return;
  const canvas = root.querySelector("canvas");
  const tools = root.querySelector(".fx-tools");
  const progress = root.querySelector("progress");
  const amount = root.querySelector(".fx-amount");
  const state = (name) => {
    for (const panel of root.querySelectorAll("[data-state]")) panel.hidden = panel.dataset.state !== name;
    canvas.hidden = name !== "shown";
    tools.hidden = name !== "shown";
  };

  // Les octets du fichier en positions et normales, ou une erreur s'il est illisible.
  const parse = (buffer) => {
    const view = new DataView(buffer);
    const count = buffer.byteLength >= 84 ? view.getUint32(80, true) : 0;
    let points;
    if (count > 0 && buffer.byteLength === 84 + count * 50) {
      points = new Float32Array(count * 9);
      for (let triangle = 0; triangle < count; triangle++)
        for (let k = 0; k < 9; k++) points[triangle * 9 + k] = view.getFloat32(84 + triangle * 50 + 12 + k * 4, true);
    } else {
      const text = new TextDecoder().decode(buffer);
      if (!/^\s*solid/.test(text) || !/endsolid/.test(text)) throw new Error("not an STL file");
      const values = [];
      for (const found of text.matchAll(/vertex\s+(\S+)\s+(\S+)\s+(\S+)/g)) values.push(+found[1], +found[2], +found[3]);
      points = Float32Array.from(values);
    }
    if (!points.length || points.length % 9) throw new Error("no complete triangle");
    const low = [Infinity, Infinity, Infinity];
    const high = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < points.length; i++) {
      const value = points[i];
      if (!Number.isFinite(value)) throw new Error("bad number");
      if (value < low[i % 3]) low[i % 3] = value;
      if (value > high[i % 3]) high[i % 3] = value;
    }
    // Pièce centrée, ramenée dans une sphère de rayon 1.
    const middle = low.map((value, axis) => (value + high[axis]) / 2);
    const radius = Math.hypot(high[0] - low[0], high[1] - low[1], high[2] - low[2]) / 2;
    if (!(radius > 0)) throw new Error("flat point");
    for (let i = 0; i < points.length; i++) points[i] = (points[i] - middle[i % 3]) / radius;
    const normals = new Float32Array(points.length);
    for (let i = 0; i < points.length; i += 9) {
      const ux = points[i + 3] - points[i], uy = points[i + 4] - points[i + 1], uz = points[i + 5] - points[i + 2];
      const vx = points[i + 6] - points[i], vy = points[i + 7] - points[i + 1], vz = points[i + 8] - points[i + 2];
      const x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx;
      const length = Math.hypot(x, y, z) || 1;
      for (let corner = 0; corner < 9; corner += 3) normals.set([x / length, y / length, z / length], i + corner);
    }
    return { points, normals };
  };

  const show = (mesh) => {
    const gl = canvas.getContext("webgl", { antialias: true });
    if (!gl) return state("webgl");
    const shader = (kind, source) => {
      const made = gl.createShader(kind);
      gl.shaderSource(made, source);
      gl.compileShader(made);
      return made;
    };
    let turn, lean, zoom, uniform;
    const home = () => { turn = -0.65; lean = 0.5; zoom = 1; };
    // L'axe Z du fichier est vertical à l'écran, comme sur un plateau d'impression.
    const setup = () => {
      const program = gl.createProgram();
      gl.attachShader(program, shader(gl.VERTEX_SHADER, `
        attribute vec3 point; attribute vec3 normal; attribute vec3 tint; uniform float turn, lean, zoom; uniform vec2 fit; varying vec3 facing; varying vec3 teinte;
        vec3 place(vec3 v) {
          float c = cos(turn), s = sin(turn), x = v.x * c - v.y * s, y = v.x * s + v.y * c;
          float cl = cos(lean), sl = sin(lean);
          return vec3(x, v.z * cl + y * sl, v.z * sl - y * cl);
        }
        void main() { vec3 p = place(point); facing = place(normal); teinte = tint; gl_Position = vec4(p.xy * fit * zoom, -p.z * 0.5, 1.0); }`));
      gl.attachShader(program, shader(gl.FRAGMENT_SHADER, `
        precision mediump float; uniform vec3 baseColor; uniform float useTint; varying vec3 facing; varying vec3 teinte;
        void main() { float light = 0.5 + 0.5 * abs(dot(normalize(facing), normalize(vec3(-0.35, 0.55, 0.76)))); vec3 color = mix(baseColor, teinte, useTint); gl_FragColor = vec4(color * light, 1.0); }`));
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return false;
      gl.useProgram(program);
      const tints = mesh.tints || new Float32Array(mesh.points.length).fill(1);
      for (const [name, data] of [["point", mesh.points], ["normal", mesh.normals], ["tint", tints]]) {
        gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
        gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
        const slot = gl.getAttribLocation(program, name);
        gl.enableVertexAttribArray(slot);
        gl.vertexAttribPointer(slot, 3, gl.FLOAT, false, 0, 0);
      }
      uniform = Object.fromEntries(["turn", "lean", "zoom", "fit", "baseColor", "useTint"].map((name) => [name, gl.getUniformLocation(program, name)]));
      gl.enable(gl.DEPTH_TEST);
      return true;
    };
    const draw = () => {
      const scale = window.devicePixelRatio || 1;
      const width = Math.round(canvas.clientWidth * scale), height = Math.round(canvas.clientHeight * scale);
      if (!width || !height) return;
      if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
      gl.viewport(0, 0, width, height);
      const side = Math.min(width, height) * 0.92;
      const hex = getComputedStyle(root).getPropertyValue("--part").trim();
      gl.uniform3fv(uniform.baseColor, [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16) / 255));
      gl.uniform1f(uniform.useTint, mesh.tinted ? 1 : 0);
      gl.uniform2f(uniform.fit, side / width, side / height);
      gl.uniform1f(uniform.turn, turn);
      gl.uniform1f(uniform.lean, lean);
      gl.uniform1f(uniform.zoom, zoom);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLES, 0, mesh.points.length / 3);
    };
    const move = (byTurn, byLean, factor) => {
      turn += byTurn;
      lean = Math.max(-1.55, Math.min(1.55, lean + byLean));
      zoom = Math.max(0.3, Math.min(8, zoom * factor));
      draw();
    };

    home();
    if (!setup()) return state("webgl");
    state("shown");
    draw();

    const fingers = new Map();
    const spread = () => {
      const [a, b] = [...fingers.values()];
      return Math.hypot(a.x - b.x, a.y - b.y);
    };
    canvas.addEventListener("pointerdown", (event) => {
      canvas.setPointerCapture(event.pointerId);
      fingers.set(event.pointerId, { x: event.clientX, y: event.clientY });
    });
    canvas.addEventListener("pointermove", (event) => {
      const before = fingers.get(event.pointerId);
      if (!before) return;
      const apart = fingers.size === 2 ? spread() : 0;
      fingers.set(event.pointerId, { x: event.clientX, y: event.clientY });
      if (fingers.size === 1) move((event.clientX - before.x) / 120, (event.clientY - before.y) / 120, 1);
      else if (apart > 0) move(0, 0, spread() / apart);
    });
    for (const end of ["pointerup", "pointercancel"]) canvas.addEventListener(end, (event) => fingers.delete(event.pointerId));
    canvas.addEventListener("wheel", (event) => {
      event.preventDefault();
      move(0, 0, event.deltaY < 0 ? 1.1 : 1 / 1.1);
    }, { passive: false });
    const actions = {
      ArrowLeft: () => move(-0.2, 0, 1), ArrowRight: () => move(0.2, 0, 1),
      ArrowUp: () => move(0, -0.2, 1), ArrowDown: () => move(0, 0.2, 1),
      "+": () => move(0, 0, 1.25), "-": () => move(0, 0, 0.8),
      reset: () => { home(); draw(); },
    };
    // Plein écran par la mise en page : marche aussi là où le navigateur n'a pas de mode plein écran (iPhone).
    const full = tools.querySelector("[data-full]");
    const enlarge = (on) => {
      root.parentElement.classList.toggle("fx-full", on);
      document.documentElement.style.overflow = on ? "hidden" : "";
      full.textContent = on ? full.dataset.leave : full.dataset.full;
    };
    full.addEventListener("click", () => enlarge(!root.parentElement.classList.contains("fx-full")));
    document.addEventListener("keydown", (event) => { if (event.key === "Escape") enlarge(false); });
    canvas.addEventListener("keydown", (event) => {
      const action = actions[event.key];
      if (action) { event.preventDefault(); action(); }
    });
    for (const button of tools.querySelectorAll("[data-act]")) button.addEventListener("click", () => actions[button.dataset.act]());
    new ResizeObserver(draw).observe(canvas);
    matchMedia("(prefers-color-scheme: dark)").addEventListener("change", draw);
    canvas.addEventListener("webglcontextlost", (event) => event.preventDefault());
    canvas.addEventListener("webglcontextrestored", () => { if (setup()) draw(); });
  };

  // Lecture d'un 3MF : l'archive ZIP est lue en mémoire, bornée (entrées et
  // taille décompressée), et le modèle XML ne peut demander aucun réseau.
  const enfants = (el, nom) => [...(el ? el.children : [])].filter((c) => c.localName === nom);
  const premierEnfant = (el, nom) => enfants(el, nom)[0] || null;
  const attr = (el, nom) => (el ? el.getAttribute(nom) : null);
  const normalesDe = (points) => {
    const normals = new Float32Array(points.length);
    for (let i = 0; i < points.length; i += 9) {
      const ux = points[i + 3] - points[i], uy = points[i + 4] - points[i + 1], uz = points[i + 5] - points[i + 2];
      const vx = points[i + 6] - points[i], vy = points[i + 7] - points[i + 1], vz = points[i + 8] - points[i + 2];
      const x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx;
      const length = Math.hypot(x, y, z) || 1;
      for (let corner = 0; corner < 9; corner += 3) normals.set([x / length, y / length, z / length], i + corner);
    }
    return normals;
  };
  const couleur = (valeur, défaut) => {
    const found = /^#([0-9a-f]{6})([0-9a-f]{2})?$/i.exec((valeur || "").trim());
    if (!found) return défaut;
    return [1, 3, 5].map((at) => parseInt(found[1].slice(at - 1, at + 1), 16) / 255);
  };
  const transformer = (m, x, y, z) => [
    x * m[0] + y * m[3] + z * m[6] + m[9],
    x * m[1] + y * m[4] + z * m[7] + m[10],
    x * m[2] + y * m[5] + z * m[8] + m[11],
  ];
  const direction = (m, v) => [
    v[0] * m[0] + v[1] * m[3] + v[2] * m[6],
    v[0] * m[1] + v[1] * m[4] + v[2] * m[7],
    v[0] * m[2] + v[1] * m[5] + v[2] * m[8],
  ];
  const composer = (locale, parent) => {
    const ex = direction(parent, [locale[0], locale[1], locale[2]]);
    const ey = direction(parent, [locale[3], locale[4], locale[5]]);
    const ez = direction(parent, [locale[6], locale[7], locale[8]]);
    const t = transformer(parent, locale[9], locale[10], locale[11]);
    return [...ex, ...ey, ...ez, ...t];
  };
  const identité = [1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0];
  const matrice = (texte) => {
    if (!texte || !texte.trim()) return identité;
    const valeurs = texte.trim().split(/\s+/).map(Number);
    if (valeurs.length !== 12 || valeurs.some((v) => !Number.isFinite(v))) throw new Error("bad transform");
    return valeurs;
  };
  const parse3mf = async (bytes) => {
    if (typeof DecompressionStream === "undefined") throw new Error("no inflate");
    const MAX_ENTREES = 1024, MAX_DECOMPRESSE = 64 * 1024 * 1024;
    const vue = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (bytes.length < 22 || vue.getUint32(0, true) !== 0x04034b50) throw new Error("not a zip");
    let fin = -1;
    for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 22 - 65535); i--) {
      if (vue.getUint32(i, true) === 0x06054b50) { fin = i; break; }
    }
    if (fin < 0) throw new Error("missing zip directory");
    const nombre = vue.getUint16(fin + 10, true);
    const tailleAnnuaire = vue.getUint32(fin + 12, true);
    const débutAnnuaire = vue.getUint32(fin + 16, true);
    if (!nombre || nombre > MAX_ENTREES || débutAnnuaire + tailleAnnuaire > bytes.length) throw new Error("bad zip directory");
    const utf8 = new TextDecoder();
    const entrées = new Map();
    let p = débutAnnuaire, total = 0;
    for (let n = 0; n < nombre; n++) {
      if (p + 46 > bytes.length || vue.getUint32(p, true) !== 0x02014b50) throw new Error("bad zip entry");
      const drapeaux = vue.getUint16(p + 8, true), méthode = vue.getUint16(p + 10, true);
      const comprimé = vue.getUint32(p + 20, true), décompressé = vue.getUint32(p + 24, true);
      const nlen = vue.getUint16(p + 28, true), elen = vue.getUint16(p + 30, true), clen = vue.getUint16(p + 32, true);
      const offset = vue.getUint32(p + 42, true);
      if (p + 46 + nlen > bytes.length) throw new Error("zip name outside");
      if (drapeaux & 1) throw new Error("encrypted zip");
      if (méthode !== 0 && méthode !== 8) throw new Error("unsupported zip method");
      if (comprimé === 0xffffffff || décompressé === 0xffffffff || offset === 0xffffffff) throw new Error("zip64");
      if (décompressé > MAX_DECOMPRESSE || total + décompressé > MAX_DECOMPRESSE) throw new Error("archive too large");
      if (décompressé > 1024 * 1024 && comprimé > 0 && décompressé > comprimé * 200) throw new Error("zip bomb");
      const nom = utf8.decode(bytes.subarray(p + 46, p + 46 + nlen));
      if (offset + 30 > bytes.length || vue.getUint32(offset, true) !== 0x04034b50) throw new Error("bad zip local header");
      const lnlen = vue.getUint16(offset + 26, true), lelen = vue.getUint16(offset + 28, true);
      const début = offset + 30 + lnlen + lelen;
      if (début + comprimé > bytes.length) throw new Error("zip data outside");
      entrées.set(nom, { méthode, début, comprimé, décompressé });
      total += décompressé;
      p += 46 + nlen + elen + clen;
    }
    const noms = [...entrées.keys()];
    const nomModèle = noms.find((nom) => nom.toLowerCase() === "3d/3dmodel.model")
      || noms.find((nom) => /^3d\/.*\.model$/i.test(nom))
      || noms.find((nom) => /\.model$/i.test(nom));
    if (!nomModèle) throw new Error("no model part");
    const membre = entrées.get(nomModèle);
    let xmlOctets;
    if (membre.méthode === 0) {
      xmlOctets = bytes.subarray(membre.début, membre.début + membre.comprimé);
    } else {
      const flux = new Blob([bytes.subarray(membre.début, membre.début + membre.comprimé)]).stream()
        .pipeThrough(new DecompressionStream("deflate-raw"));
      const lecteur = flux.getReader(), morceaux = [];
      let taille = 0;
      for (;;) {
        const { done, value } = await lecteur.read();
        if (done) break;
        taille += value.length;
        if (taille > membre.décompressé || taille > MAX_DECOMPRESSE) { await lecteur.cancel(); throw new Error("member too large"); }
        morceaux.push(value);
      }
      xmlOctets = new Uint8Array(taille);
      let at = 0;
      for (const morceau of morceaux) { xmlOctets.set(morceau, at); at += morceau.length; }
    }
    const doc = new DOMParser().parseFromString(utf8.decode(xmlOctets), "application/xml");
    if (!doc.documentElement || doc.documentElement.localName !== "model"
      || [...doc.getElementsByTagName("*")].some((el) => el.localName === "parsererror")) throw new Error("bad model xml");
    const ressources = premierEnfant(doc.documentElement, "resources") || doc.documentElement;
    const groupes = new Map();
    for (const groupe of [...ressources.children].filter((el) => el.localName === "basematerials" || el.localName === "colorgroup")) {
      const id = attr(groupe, "id");
      if (!id) continue;
      const défaut = [0.68, 0.62, 0.84];
      groupes.set(id, [...groupe.children].filter((el) => el.localName === "base" || el.localName === "color")
        .map((el) => couleur(attr(el, "displaycolor") || attr(el, "color"), défaut)));
    }
    const objets = new Map();
    for (const objet of [...ressources.children].filter((el) => el.localName === "object")) {
      const id = attr(objet, "id"), type = attr(objet, "type");
      if (!id || (type && type !== "model")) continue;
      objets.set(id, {
        maillage: premierEnfant(objet, "mesh"),
        composants: premierEnfant(objet, "components"),
        pid: attr(objet, "pid"), pindex: attr(objet, "pindex"),
      });
    }
    const sortie = { points: [], tints: [] };
    const défaut = couleur(getComputedStyle(root).getPropertyValue("--part").trim(), [0.68, 0.62, 0.84]);
    const matière = (pid, pindex) => {
      const groupe = groupes.get(pid);
      if (!groupe || !groupe.length) return null;
      return groupe[Math.max(0, Math.min(groupe.length - 1, Number(pindex) || 0))] || null;
    };
    const ajouter = (id, m, pile) => {
      if (pile.size > 16 || pile.has(id)) throw new Error("component cycle");
      const objet = objets.get(id);
      if (!objet) throw new Error("missing object");
      pile.add(id);
      if (objet.maillage) {
        const sommets = enfants(premierEnfant(objet.maillage, "vertices"), "vertex").map((v) => {
          const x = Number(attr(v, "x")), y = Number(attr(v, "y")), z = Number(attr(v, "z"));
          if (![x, y, z].every(Number.isFinite)) throw new Error("bad vertex");
          return transformer(m, x, y, z);
        });
        for (const t of enfants(premierEnfant(objet.maillage, "triangles"), "triangle")) {
          const indices = [attr(t, "v1"), attr(t, "v2"), attr(t, "v3")].map((v) => Number(v));
          if (indices.some((i) => !Number.isInteger(i) || i < 0 || i >= sommets.length)) throw new Error("bad triangle");
          const pid = attr(t, "pid") || objet.pid;
          const pindex = attr(t, "pindex") ?? objet.pindex;
          const teinte = (pid !== null && pindex !== null && matière(pid, pindex)) || défaut;
          for (const i of indices) {
            sortie.points.push(...sommets[i]);
            sortie.tints.push(teinte[0], teinte[1], teinte[2]);
          }
        }
      }
      for (const composant of enfants(objet.composants, "component")) {
        const autre = attr(composant, "objectid");
        if (!autre) continue;
        ajouter(autre, composer(matrice(attr(composant, "transform")), m), pile);
      }
      pile.delete(id);
    };
    const construire = premierEnfant(doc.documentElement, "build");
    const items = enfants(construire, "item");
    if (items.length) {
      for (const item of items) {
        const id = attr(item, "objectid");
        if (id) ajouter(id, matrice(attr(item, "transform")), new Set());
      }
    } else {
      for (const id of objets.keys()) ajouter(id, identité, new Set());
    }
    if (!sortie.points.length || sortie.points.length % 9) throw new Error("no triangles");
    const points = Float32Array.from(sortie.points);
    const low = [Infinity, Infinity, Infinity], high = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i < points.length; i++) {
      if (!Number.isFinite(points[i])) throw new Error("bad number");
      if (points[i] < low[i % 3]) low[i % 3] = points[i];
      if (points[i] > high[i % 3]) high[i % 3] = points[i];
    }
    const middle = low.map((v, axis) => (v + high[axis]) / 2);
    const radius = Math.hypot(high[0] - low[0], high[1] - low[1], high[2] - low[2]) / 2;
    if (!(radius > 0)) throw new Error("flat point");
    for (let i = 0; i < points.length; i++) points[i] = (points[i] - middle[i % 3]) / radius;
    return { points, normals: normalesDe(points), tints: Float32Array.from(sortie.tints), tinted: true };
  };

  const load = async () => {
    state("loading");
    let buffer, bytes;
    try {
      const answer = await fetch(root.dataset.stl);
      if (!answer.ok || !answer.body) throw new Error(String(answer.status));
      const total = +root.dataset.size;
      bytes = new Uint8Array(total);
      const reader = answer.body.getReader();
      let got = 0;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        bytes.set(value, got);
        got += value.length;
        progress.value = got / total;
        amount.textContent = Math.round((100 * got) / total) + " %";
      }
      if (got !== total) throw new Error("incomplete download");
      buffer = bytes.buffer;
    } catch {
      return state("network");
    }
    try {
      const mesh = bytes[0] === 0x50 && bytes[1] === 0x4b ? await parse3mf(bytes) : parse(buffer);
      show(mesh);
    } catch {
      state("unreadable");
    }
  };

  root.querySelector("[data-anyway]").addEventListener("click", load);
  root.querySelector("[data-again]").addEventListener("click", load);
  if (+root.dataset.size > 30e6) state("large");
  else load();
})();
