/** What is dropped on the page: files, and folders with all in them. */

/** A file for the host; in a folder, its name has the way there. */
export interface Outgoing {
  name: string;
  /** Opened when its turn comes. */
  open: () => Promise<File>;
}

const plain = (file: File): Outgoing => ({ name: file.name, open: () => Promise.resolve(file) });

export const outgoing = (files: Iterable<File>): Outgoing[] => Array.from(files, plain);

/** A folder's entries; a browser hands them out in parts. */
async function inside(folder: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = folder.createReader();
  const all: FileSystemEntry[] = [];
  for (;;) {
    const part = await new Promise<FileSystemEntry[]>((resolve, reject) => {
      reader.readEntries(resolve, reject);
    });
    if (part.length === 0) return all.sort((a, b) => a.name.localeCompare(b.name));
    all.push(...part);
  }
}

async function* filesOf(entry: FileSystemEntry): AsyncGenerator<Outgoing> {
  if (entry.isDirectory) {
    for (const e of await inside(entry as FileSystemDirectoryEntry)) yield* filesOf(e);
  } else {
    const file = entry as FileSystemFileEntry;
    yield {
      name: entry.fullPath.replace(/^\/+/, ""),
      open: () => new Promise((resolve, reject) => file.file(resolve, reject)),
    };
  }
}

/** The files in a drop. To be called while the drop is handled: after it
 * the browser hands out nothing more. */
export function dropped(data: DataTransfer): AsyncIterable<Outgoing> | Iterable<Outgoing> {
  const entries = Array.from(data.items ?? [], (i) => i.webkitGetAsEntry?.() ?? null);
  const found = entries.filter((e) => e !== null);
  // Without folders the files as they are.
  if (!found.some((e) => e.isDirectory)) return outgoing(data.files);
  return (async function* () {
    for (const e of found) yield* filesOf(e);
  })();
}
