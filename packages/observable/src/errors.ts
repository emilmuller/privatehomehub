/** Who wants to hear about errors that no code can catch. Without anybody, they go to the console. */
export const onErrors = new Set<(error: unknown) => void>();

export function report(error: unknown): void {
  if (!onErrors.size) return console.error(error);
  for (const listener of [...onErrors]) {
    try {
      listener(error);
    } catch (another) {
      console.error(another);
    }
  }
}

/** What a wait throws after it was cancelled. It has the name that the browsers use, so all code recognizes it. */
export class CancelledError extends Error {
  override name = "AbortError";
  constructor() {
    super("This was cancelled.");
  }
}

/** Whether an error only says that something was cancelled. */
export function isCancelled(error: unknown): boolean {
  return (error as Error | null | undefined)?.name === "AbortError";
}
