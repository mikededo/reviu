# Search names by reading the version on each question

Going to a definition and listing uses need every place a name appears in one exact version of the code. Reviu keeps no index. Each question lists the files of that commit, reads their blobs from the object store in several threads, matches the name as a whole word, and parses with tree-sitter only the files that contain it. The parse says which matches define the name, which use it, and which are comments or text.

What Reviu proves from the code is presented as certain: a local, a relative import, a declaration of the same file. Everything else matches by name alone and says so.

## Considered options

Measured in release on an Apple M5 Pro with 6 threads, on a TypeScript repository of about 9,000 files and 59 MB, as medians with warm caches:

| Finding the files with a name | Time | Kept in memory |
| --- | --- | --- |
| Read them from disk | 111–131 ms | nothing |
| Read their blobs from the object store | 20 ms | nothing |
| A lazy index of the words of each blob | 67 ms once, then 0.3–11 ms | 3.2 MB per repository |

- **Read the checkout.** The slowest, and it can only answer for the files on disk: not for the old side of a diff, a comparison, or a bookmark without a checkout.
- **A lazy index.** It saves up to 20 ms on a question whose cost is parsing, and has to be kept, bounded and refreshed.
- **Language servers.** They resolve names better. They keep memory for every workspace, and some run code of the project being reviewed.

## Consequences

Nothing runs until the reader asks, and a refresh has nothing to update. What a parse finds is remembered by content and name, up to 8 MB for all workspaces, so a repeated question parses only the files that changed.

A question costs what its name costs. On that repository, with up to 12 threads, a rare name takes 25 ms, the most common one 260 ms and any of them again 8 ms; the first places show within 20 ms. An answer stops at 10,000 places and says so.

A Git checkout with local changes has no commit for them. Its unchanged files are read from the index's blobs and the rest from disk, and listing them adds about 115 ms to the first question.
