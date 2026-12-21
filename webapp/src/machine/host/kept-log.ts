const KEEP = 256 * 1024;

/** The end of a text stream: a new reader gets what is kept, then what follows. */
export class KeptLog {
  #text = '';
  readonly #readers = new Set<(text: string) => void>();

  append(text: string): void {
    if (!text) return;
    this.#text += text;
    // Cutting copies, so let it grow a little before each cut.
    if (this.#text.length > KEEP * 1.25) {
      const cut = this.#text.length - KEEP;
      this.#text = this.#text.slice(this.#text.indexOf('\n', cut) + 1 || cut);
    }
    for (const reader of this.#readers) reader(text);
  }

  follow(reader: (text: string) => void): () => void {
    if (this.#text) reader(this.#text);
    this.#readers.add(reader);
    return () => void this.#readers.delete(reader);
  }
}
