import { mkdir, readdir, readFile, writeFile } from "node:fs/promises";

const records = new URL("../../../docs/adr/", import.meta.url);
const pages = new URL("../content/docs/decisions/", import.meta.url);

await mkdir(pages, { recursive: true });
for (const name of (await readdir(records)).filter((file) =>
  file.endsWith(".md"),
)) {
  const record = await readFile(new URL(name, records), "utf8");
  const [, title, body] = /^# (.+)\n([\s\S]*)$/.exec(record) ?? [];
  if (!title) throw new Error(`${name} does not start with a "# " title`);
  const frontmatter = `---\ntitle: ${JSON.stringify(title.replaceAll("`", ""))}\n---\n`;
  await writeFile(new URL(name, pages), frontmatter + body.replace(/\]\((\d{4}-)/g, "](./$1"));
}
