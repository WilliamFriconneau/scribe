// SPDX-License-Identifier: AGPL-3.0-only
// The modules the frame hosts. To add or replace one, edit its own file; this list only
// names the files. Tab order is fixed by the router (status, plan, memory, files, todo, laws, truths, config).
import chat from "./chat.js";
import status from "./tab-status.js";
import plan from "./tab-plan.js";
import memory from "./tab-memory.js";
import files from "./tab-files.js";
import todo from "./tab-todo.js";
import laws from "./tab-laws.js";
import truths from "./tab-truths.js";
import config from "./tab-config.js";
import connections from "./page-connections.js";
import allFiles from "./page-files.js";
import settings from "./page-settings.js";
import approvals from "./page-approvals.js";
import tree from "./page-tree.js";
import veilleur from "./page-veilleur.js";
import onboarding from "./page-onboarding.js";
import roles from "./page-roles.js";

export const MODULES = [chat, status, plan, memory, files, todo, laws, truths, config, connections, allFiles, settings, approvals, tree, veilleur, onboarding, roles];
