# Open questions

Decisions were made and recorded instead of left open. The questions below can only be answered by the owner or by measurements the prototype cannot make.

1. Native GTK 4 and libadwaita client. Not in scope now. After the web interface ships, is a native client of the same API wanted (for the desktop, with the same navigation split view)? It would reuse this information architecture and the tokens, and would need its own icon set decisions.
2. Real folder count and depth. The prototype uses 46 sample folders over three levels. The live memory has about 55. Is a fourth level expected? The tree handles it by indentation, but the breadcrumb collapse pattern is the only rule beyond three.
3. Engine names. The labels shown for harnesses and models (and which of them are installable on the server) are sample values. The final list must come from the server.
4. Push notifications on iPhone. They need the web app installed and a server-side push key. Is a self-hosted push acceptable, or should the first release rely on in-app badges only?
5. Reading the Git tickets. The prototype assumes the official GitHub server for reads and a read-write mode for one folder. Which repositories are allowed to be written to, and by which token, is a security decision for the owner.

## Decisions recorded (not questions)

| Decision | Reason |
|---|---|
| Six folder tabs; the code map is a view inside Files, git tickets are a source of Todo | The owner capped tabs at six and wants code concepts absent from non-code folders |
| Tab named Todo, not Tickets | Owner wording; native and proxied sources share the name |
| Accent is a desaturated ink blue | Not violet, not orange-red, not acid green, not yellow; good contrast on both themes |
| Chat is not a tab | It is the main surface of a folder; the panel is its workbench |
| Phone bottom bar: Chat, Memory, Todo, Laws, More | Five slots; Files, Truths and Config live in More with the global entries |
| Panel width 460 px default, 340 to 720 px range, one width for all tabs | Removes the width jump between tabs |
| Dense 34 px desktop rows | Linear-like density with a pointer; 44 px on touch |
| Toast duration 6 s | Time to reach Undo |
| Geist | Already vendored under an open licence |
| Prototype data in French, interface in French with English switch | The owner is French speaking; sample content stays French |
