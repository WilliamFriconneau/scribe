// SPDX-License-Identifier: AGPL-3.0-only
// Guided creation of a folder (#348): name and parent, template, bot mode, job description and
// workflow, then a summary before anything is created. Nothing is written until "Create".

import { whyFailed } from "../core/errors.js";
import { h } from "../core/dom.js";
import { openDialog } from "../components/overlay.js";
import { statusPage, skeleton } from "../components/feedback.js";
import { field, input, textarea, select, button } from "../components/index.js";

export const TEMPLATES = ["blank", "software", "object", "game"];
const MODES = ["plan", "exec", "hybrid"];
const TEXT_MAX = 1200;

/** Short folder identifier derived from the visible name (lowercase ASCII, digits, hyphens). */
export function slugify(text) {
  return String(text || "")
    .normalize("NFD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/-+$/g, "");
}

function flatten(nodes, depth = 0, out = []) {
  for (const node of nodes || []) {
    out.push({ id: node.id, label: node.label, depth });
    flatten(node.children || [], depth + 1, out);
  }
  return out;
}

/**
 * Open the new-folder wizard. `onCreated(id)` runs after the server created the folder; closing
 * or cancelling never writes anything.
 */
export function openNewFolder({ services, parentId = "", onCreated }) {
  const { api, i18n, ui } = services;
  const t = i18n.t;
  const state = {
    step: 1,
    name: "",
    parent: parentId || "",
    template: "blank",
    mode: parentId ? "hybrid" : "plan",
    modeTouched: false,
    role: "",
    job: "",
    workflow: "",
  };
  let folders = [];
  let existingIds = new Set();
  let roles = [];
  let loading = true;
  let loadError = null; // the error of the last load, if it failed
  let submitting = false;

  const body = h("div", { class: "nf" });
  const cancel = button({ label: t("a.cancel"), onClick: () => dialog.close() });
  const back = button({ label: t("newfolder.back"), onClick: () => { state.step = Math.max(1, state.step - 1); draw(); } });
  const next = button({ label: t("newfolder.next"), variant: "suggested", onClick: () => onNext() });
  const dialog = openDialog({
    title: t("newfolder.title"),
    body,
    footer: [cancel, back, next],
    wide: true,
    initialFocus: ".dbody button, .dbody input",
  });

  function parentLabel() {
    const found = folders.find((folder) => folder.id === state.parent);
    return found ? found.label : t("newfolder.parent.root");
  }

  function templateLabel() {
    return t(`newfolder.template.${state.template}`);
  }

  function modeLabel(mode = state.mode) {
    return t(`newfolder.mode.${mode}`);
  }

  function roleOf() {
    return roles.find((role) => role.id === state.role) || null;
  }

  function roleLabel() {
    const role = roleOf();
    return role ? role.label : t("newfolder.role.none");
  }

  function nameProblem() {
    const label = state.name.trim();
    if (!label) return t("newfolder.error.name");
    const id = slugify(label);
    if (!id) return t("newfolder.error.name");
    if (existingIds.has(id)) return t("newfolder.error.duplicate");
    return "";
  }

  function paintFooter() {
    cancel.hidden = false;
    back.hidden = loading || loadError || state.step === 1;
    next.hidden = loading || loadError;
    back.disabled = submitting;
    cancel.disabled = submitting;
    next.disabled = submitting;
    next.setAttribute("aria-busy", submitting ? "true" : "false");
    next.classList.toggle("pending", submitting);
    next.textContent = submitting ? t("newfolder.creating") : state.step === 5 ? t("newfolder.create") : t("newfolder.next");
  }

  function stepHead(titleKey, textKey) {
    return h("div", { class: "nf-head" },
      h("p", { class: "nf-progress" }, t("newfolder.step", { n: state.step })),
      h("h3", { class: "nf-title" }, t(titleKey)),
      h("p", { class: "nf-text" }, t(textKey)));
  }

  function radioChoices(name, legend, options, value, onPick) {
    const group = h("fieldset", { class: "nf-choices" }, h("legend", { class: "sr-only" }, legend));
    for (const option of options) {
      const radio = h("input", { type: "radio", name, value: option.value, checked: option.value === value });
      radio.addEventListener("change", () => {
        if (radio.checked) onPick(option.value);
      });
      group.append(h("label", { class: `nf-choice${option.value === value ? " sel" : ""}` },
        radio,
        h("span", { class: "nf-choice-body" },
          h("strong", null, option.label),
          option.text ? h("span", { class: "nf-choice-text" }, option.text) : null)));
    }
    return group;
  }

  function counter(value) {
    return h("span", { class: "hint nf-count" }, t("newfolder.count", { n: value.length, max: TEXT_MAX }));
  }

  function drawStep1() {
    const nameInput = input("text", { maxlength: "120", autocomplete: "off", required: "", placeholder: t("newfolder.name.placeholder") });
    nameInput.value = state.name;
    const error = h("span", { class: "err", role: "alert", hidden: true });
    const nameField = field({ label: t("newfolder.name"), control: nameInput, hint: t("newfolder.name.hint") });
    nameField.append(error);
    const showError = (message) => {
      error.textContent = message || "";
      error.hidden = !message;
      if (message) {
        nameInput.setAttribute("aria-invalid", "true");
        nameInput.setAttribute("aria-describedby", `${nameInput.id}-err`);
        error.id = `${nameInput.id}-err`;
      } else {
        nameInput.removeAttribute("aria-invalid");
        nameInput.removeAttribute("aria-describedby");
      }
    };
    nameInput.addEventListener("input", () => {
      state.name = nameInput.value;
      showError(nameProblem());
    });
    const parentSelect = select([
      { value: "", label: t("newfolder.parent.root") },
      ...folders.map((folder) => ({ value: folder.id, label: `${"\u00a0\u00a0".repeat(folder.depth)}${folder.label}` })),
    ], { value: state.parent });
    parentSelect.addEventListener("change", () => {
      state.parent = parentSelect.value;
      if (!state.modeTouched) state.mode = state.parent ? "hybrid" : "plan";
    });
    const step = h("div", { class: "nf-step" },
      stepHead("newfolder.step1.title", "newfolder.step1.text"),
      nameField,
      field({ label: t("newfolder.parent"), control: parentSelect, hint: t("newfolder.parent.hint") }));
    step.showNameError = showError;
    step.focusFirst = () => nameInput.focus();
    return step;
  }

  function drawStep2() {
    const group = radioChoices("nf-template", t("newfolder.template.legend"), TEMPLATES.map((id) => ({
      value: id,
      label: t(`newfolder.template.${id}`),
      text: t(`newfolder.template.${id}.text`),
    })), state.template, (value) => {
      state.template = value;
      state.job = t(`newfolder.template.${value}.job`);
      state.workflow = t(`newfolder.template.${value}.workflow`);
      draw();
    });
    return h("div", { class: "nf-step" }, stepHead("newfolder.step2.title", "newfolder.step2.text"), group);
  }

  function drawStep3() {
    const group = radioChoices("nf-mode", t("newfolder.mode.legend"), MODES.map((id) => ({
      value: id,
      label: t(`newfolder.mode.${id}`),
      text: t(`newfolder.mode.${id}.text`),
    })), state.mode, (value) => {
      state.mode = value;
      state.modeTouched = true;
      draw();
    });
    return h("div", { class: "nf-step" }, stepHead("newfolder.step3.title", "newfolder.step3.text"), group);
  }

  function drawStep4() {
    const roleSelect = select([
      { value: "", label: t("newfolder.role.none") },
      ...roles.map((role) => ({ value: role.id, label: role.label })),
    ], { value: state.role });
    const roleInfo = h("p", { class: "nf-roleinfo" });
    const paintRole = () => {
      const role = roleOf();
      if (!role) {
        roleInfo.hidden = true;
        roleInfo.textContent = "";
        return;
      }
      const lines = [];
      if (role.skills.length) lines.push(t("newfolder.role.skills", { skills: role.skills.map((skill) => skill.name).join(", ") }));
      if (role.method) lines.push(t("newfolder.role.method", { method: role.method }));
      roleInfo.textContent = lines.join(" ");
      roleInfo.hidden = lines.length === 0;
    };
    roleSelect.addEventListener("change", () => {
      state.role = roleSelect.value;
      paintRole();
    });
    paintRole();
    const jobInput = textarea({ maxlength: String(TEXT_MAX), rows: "4", placeholder: t("newfolder.job.placeholder") });
    jobInput.value = state.job;
    const jobCount = counter(state.job);
    jobInput.addEventListener("input", () => {
      state.job = jobInput.value;
      jobCount.textContent = t("newfolder.count", { n: state.job.length, max: TEXT_MAX });
    });
    const jobField = field({ label: t("newfolder.job"), control: jobInput, hint: t("newfolder.job.hint") });
    jobField.append(jobCount);
    const workflowInput = textarea({ maxlength: String(TEXT_MAX), rows: "6", placeholder: t("newfolder.workflow.placeholder") });
    workflowInput.value = state.workflow;
    const workflowCount = counter(state.workflow);
    workflowInput.addEventListener("input", () => {
      state.workflow = workflowInput.value;
      workflowCount.textContent = t("newfolder.count", { n: state.workflow.length, max: TEXT_MAX });
    });
    const workflowField = field({ label: t("newfolder.workflow"), control: workflowInput, hint: t("newfolder.workflow.hint") });
    workflowField.append(workflowCount);
    return h("div", { class: "nf-step" },
      stepHead("newfolder.step4.title", "newfolder.step4.text"),
      field({ label: t("newfolder.role"), control: roleSelect, hint: t("newfolder.role.hint") }),
      roleInfo,
      jobField,
      workflowField);
  }

  function drawStep5() {
    const summaryError = h("p", { class: "err nf-error", role: "alert", hidden: true });
    const row = (labelKey, value, wrap = false) => h("div", { class: "nf-sum-row" },
      h("dt", null, t(labelKey)),
      h("dd", { class: wrap ? "wrap" : undefined }, value));
    const job = state.job.trim();
    const workflow = state.workflow.trim();
    const summary = h("dl", { class: "nf-summary" },
      row("newfolder.summary.name", state.name.trim() || "—"),
      row("newfolder.summary.parent", state.parent ? parentLabel() : t("newfolder.summary.root")),
      row("newfolder.summary.template", templateLabel()),
      row("newfolder.summary.mode", modeLabel()),
      row("newfolder.summary.role", roleLabel()),
      row("newfolder.summary.job", job || t("newfolder.summary.empty"), true),
      row("newfolder.summary.workflow", workflow || t("newfolder.summary.empty"), true));
    const step = h("div", { class: "nf-step" }, stepHead("newfolder.step5.title", "newfolder.step5.text"), summary, summaryError);
    step.showSubmitError = (message) => {
      summaryError.textContent = message || "";
      summaryError.hidden = !message;
    };
    return step;
  }

  function draw() {
    paintFooter();
    if (loading) {
      body.replaceChildren(h("div", { class: "nf-step" }, h("p", { class: "nf-progress" }, t("newfolder.loading")), skeleton({ rows: 3 })));
      return;
    }
    if (loadError) {
      body.replaceChildren(statusPage({ icon: loadError.offline ? "offline" : "warn", title: t("newfolder.load.error"), text: whyFailed(loadError, t("newfolder.load.error.text"), t("err.failed")), action: { label: t("a.retry"), onClick: load }, compact: true }));
      return;
    }
    const step = state.step === 1 ? drawStep1() : state.step === 2 ? drawStep2() : state.step === 3 ? drawStep3() : state.step === 4 ? drawStep4() : drawStep5();
    body.replaceChildren(step);
    dialog.el.querySelector(".dbody")?.scrollTo({ top: 0 });
  }

  function onNext() {
    if (submitting) return;
    if (state.step === 1) {
      const problem = nameProblem();
      if (problem) {
        body.querySelector(".nf-step")?.showNameError?.(problem);
        body.querySelector("input[type=text]")?.focus();
        return;
      }
      state.step = 2;
      draw();
      return;
    }
    if (state.step < 5) {
      state.step += 1;
      draw();
      return;
    }
    submit();
  }

  async function submit() {
    const label = state.name.trim();
    const id = slugify(label);
    if (!id || existingIds.has(id)) {
      state.step = 1;
      draw();
      body.querySelector(".nf-step")?.showNameError?.(existingIds.has(id) ? t("newfolder.error.duplicate") : t("newfolder.error.name"));
      body.querySelector("input[type=text]")?.focus();
      return;
    }
    const laws = [];
    const job = state.job.trim();
    const workflow = state.workflow.trim();
    if (job) laws.push({ kind: "law", title: t("newfolder.law.job"), text: job });
    if (workflow) laws.push({ kind: "law", title: t("newfolder.law.workflow"), text: workflow });
    const payload = {
      name: id,
      label,
      parent: state.parent || null,
      mode: state.mode,
      roles: state.role ? [state.role] : null,
      laws,
    };
    submitting = true;
    paintFooter();
    try {
      const data = await api.post("spaces", payload);
      dialog.close(true);
      ui.toast({ message: t("newfolder.created", { name: label }) });
      try {
        await onCreated?.(data.space?.id || id);
      } catch {
        /* the folder exists; the tree will show its own error if the reload fails */
      }
    } catch (error) {
      submitting = false;
      const duplicate = error?.status === 409 || error?.field === "name";
      if (duplicate) {
        state.step = 1;
        draw();
        body.querySelector(".nf-step")?.showNameError?.(t("newfolder.error.duplicate"));
        body.querySelector("input[type=text]")?.focus();
        return;
      }
      paintFooter();
      const message = error?.offline ? t("newfolder.error.offline") : t("newfolder.error.failed");
      if (state.step === 5) body.querySelector(".nf-step")?.showSubmitError?.(message);
      else {
        state.step = 5;
        draw();
        body.querySelector(".nf-step")?.showSubmitError?.(message);
      }
    }
  }

  async function load() {
    loading = true;
    loadError = null;
    draw();
    try {
      const [tree, library] = await Promise.all([api.tree(), api.get("roles").catch(() => ({ roles: [] }))]);
      folders = flatten(tree.tree || []);
      existingIds = new Set(folders.map((folder) => folder.id));
      roles = (library.roles || []).map((role) => ({
        id: role.name,
        label: role.label || role.name,
        method: role.method || "",
        skills: (role.skills || []).map((skill) => ({ name: skill.name })),
      }));
      if (state.parent && !existingIds.has(state.parent)) state.parent = "";
      if (!state.modeTouched) state.mode = state.parent ? "hybrid" : "plan";
      loading = false;
      draw();
      if (state.step === 1) body.querySelector("input[type=text]")?.focus();
    } catch {
      loading = false;
      loadError = true;
      draw();
    }
  }

  load();
  return dialog;
}
