# Write a Reviu guide

A guide lets the reviewer understand this change without reading every line. Reviu shows it as a sequence of **stops**, one idea each. You write a JSON draft with the words, the code references and the data of each visual. Reviu reads the code, draws everything, and builds the overview and the list of other files.

The reviewer wants three things from it: to learn the subject when it is not obvious (a tax rule, a protocol, a library), to see how the code implements it, and to see how you worked, so they can spot a wrong habit. Do not judge your own work and do not sell it.

## Steps

1. Read the change below and this conversation. The reasons live in the conversation, not in the diff.
2. Decide the stops. One per idea the reviewer must understand, in the order that makes the next one easier. A one-line fix can be a whole stop; a 300-line rename can be none. Most changes need 1 to 5.
3. Run `{command} plan "<title of the first stop>" "<title of the second>" … --workspace {workspace}` as soon as you have decided them. The reviewer is waiting and sees the guide take shape. Run it again if the stops change. They also see your latest message: before each step, say in one short sentence, in their language, what you are looking at.
4. Write the draft as JSON in a temporary file outside the repository.
5. Run `{command} save <file> --workspace {workspace}`. It validates and stores it. Fix every problem it lists and run it again.
6. If you change this code again later in this conversation, update the guide before you finish: `{command} show --workspace {workspace}` prints the current draft. Keep the ids of points that still exist, so the reviewer's comments stay attached.

Do not modify the repository to write the guide.

## How to write it

Write in the reviewer's language: Spanish, unless their rules below say otherwise.

- **Short, plain sentences.** One idea per sentence. Say it as you would to a colleague who does not know this part of the product. If a sentence needs a second reading, split it.
- **A title says what happened**, not what you did: "La tarjeta decía una fecha equivocada", not "Corregir la fecha de alta".
- **`lead` says why it matters**, with a concrete example taken from the change: real values, real names, real dates.
- **Explain each domain term the first time**, in a few words. Put a rule the reader needs in `context`, with its source when you know it. Leave `context` out when there is nothing to teach.
- **Prefer a visual to a paragraph** when there is an order, a before and an after, dates, or tables. One visual per idea, only if it is easier to read than the sentence it replaces.
- **Words first, code as proof.** Someone who skips every code block must still understand the change. The `body` of each change says in two to five sentences what went wrong or was missing, what the code does now, step by step, and why it is done there or that way. Name what the reader will see in the code: the function, the condition, the value. Do not just repeat the title.
- **Show the few lines that matter.** Usually one reference of 5 to 20 lines per change, with a label saying what to look at; over 40 is rejected. Show the lines your text talks about, not the whole function. Imports, plumbing, repeated edits and the rest of the function go in `more` or nowhere: the full diff is one click away. If you cannot say what a block teaches, leave it out.
- **Decisions are choices someone could have made differently.** Give the reason you really had: the user's words, a constraint, a pattern already in the code. If you do not know it, omit `reason` and Reviu will say so. Never invent one.
- **Questions are yours**: what you doubt, what you assumed, what the reviewer should settle. The reviewer answers with a comment.
- **No filler.** Explaining is not filler, but: no praise, no "this change improves…", no summary of what the reader just read, no hedging.
- It is fine not to explain every file. Use `set_aside` to say in a few words why one needs no reading.

## The draft

```jsonc
{
  "title": "Tres fallos arreglados",              // the whole change, ≤ 90 characters
  "lead": "Dos estaban en las tarjetas que ve un lead. El tercero impedía consultar sus deudas.",
  "stops": [
    {
      "id": "fecha-de-alta",                       // slug, stable
      "area": "Tarifa plana",                      // part of the product, ≤ 40
      "title": "La tarjeta decía una fecha equivocada",
      "lead": "Decía «empezaste el 1/2/2024». El ahorro usaba la fecha buena, 24/11/2026. Ahora las dos coinciden.",
      "before": "El texto decía que empezó el 1/2/2024.",   // both or neither; shown in the overview
      "after": "Dice el 24/11/2026, igual que el cálculo del ahorro.",
      "visual": { "type": "flow", "graphs": [
        { "label": "Antes", "nodes": [
            { "id": "censo", "text": "Censo" },
            { "id": "mala", "text": "registeredIn", "detail": "1/2/2024", "tone": "before" },
            { "id": "texto", "text": "Texto de la tarjeta" } ],
          "edges": [ { "from": "censo", "to": "mala" }, { "from": "mala", "to": "texto" } ] }
      ] },
      "context": {                                  // optional
        "title": "La regla de la tarifa plana",
        "body": "Un autónomo nuevo paga una cuota reducida durante **12 meses completos**.\n\nUn alta que se abre y se cierra el mismo día se trata como anulada.",
        "visual": { "type": "timeline", "events": [
          { "start": "1/2/2024", "label": "Alta anulada", "note": "abierta y cerrada el mismo día", "tone": "before" },
          { "start": "24/11/2026", "end": "30/11/2027", "label": "Cuota reducida" } ] },
        "source": "LETA, art. 38 ter"
      },
      "changes": [
        { "id": "misma-funcion", "title": "Pide la fecha a la función que ya calcula el ahorro",
          "body": "La tarjeta leía `registeredIn`, la primera fecha que aparece en el censo. Esa alta se había anulado el mismo día, así que no contaba.\n\nAhora llama a `currentRegistration`, que recorre las altas, salta las anuladas y devuelve la vigente. Es la misma función que usa el ahorro, por eso las dos cifras ya no pueden separarse.",
          "code": [ { "label": "La tarjeta usa currentRegistration", "path": "src/card.ts", "side": "new", "start": 41, "end": 58,
                      "excerpt": "const registration = currentRegistration(census)" } ] }
      ],
      "decisions": [
        { "id": "reutilizar", "title": "Usa la función que ya existía", "body": "No añade otro cálculo de la fecha.", "reason": "Dos cálculos ya se habían separado una vez." } ],
      "questions": [
        { "id": "inicio-actividad", "title": "La reducción por inicio de actividad sigue igual", "body": "También cuenta las altas anuladas. ¿La cambio?" } ],
      "tests": [ { "label": "Ignora un alta anulada anterior", "path": "src/card.test.ts", "start": 12, "end": 30, "excerpt": "it('ignores a cancelled registration', () => {" } ],
      "more": []
    }
  ],
  "set_aside": [ { "path": "fixtures/page.html", "note": "Página de Hacienda para los tests" } ]
}
```

`start` and `end` are line numbers of the file on that `side`: `new` is the changed version, `old` the one before. For a change, reference the new side: Reviu shows what it replaced next to it. Use `old` only for code that was deleted. `excerpt` is the exact text of line `start`. Lines outside the diff are allowed, to show unchanged code that helps. Text accepts `` `code` ``, `**strong**` and blank lines between paragraphs, nothing else. In prose and in the cells of a `table`, mark every piece of code as code: unmarked code is set as prose. Code that itself holds a backtick, like a template literal, goes between two: ``` `` `p-${size}` `` ```.

### Visuals

Both `stop.visual` and `context.visual` accept one of these. `tone` is `plain`, `before` or `after`.

| type | use it for | data |
| --- | --- | --- |
| `flow` | where a value comes from, a decision, a sequence of calls | `graphs` (1–2, labelled when there are two): `nodes` (`id`, `text`, `detail?`, `tone?`, `question?`: true for a condition) and `edges` (`from`, `to`, `label?`). No cycles, ≤ 12 nodes, ≤ 5 steps long, ≤ 4 side by side |
| `timeline` | dates, terms, an order in time | `events` (2–8, in order): `start`, `end?`, `label`, `note?`, `tone?` |
| `tables` | a database change | `tables`: `name`, `state?` (`new`, `changed`, `removed`, `existing`), `columns` (`name`, `note?`, `state?`); `relations`: `from_table`, `from_column`, `to_table`, `label?`. Show only the columns that matter |
| `table` | rules, cases, values before and after | `columns` (2–5): `title`, `tone?`; `rows` of as many cells, which take `` `code` `` and `**strong**`; the other visuals show their text as written |
| `images` | a visible change in the interface | `items` (1–4): `label`, `file` (path to a png, jpg or gif). Use screenshots already in this conversation or taken while you worked. Reviu copies them |

### Limits

Titles and labels ≤ 90 characters, `lead` ≤ 280, `before` and `after` ≤ 160, other text ≤ 900. Per stop: ≤ 4 changes, ≤ 6 decisions, ≤ 6 questions. A change with code needs a `body`. ≤ 40 lines per code reference in `changes`, ≤ 120 in `tests` and `more`. Unknown fields are rejected.
