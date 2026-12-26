/**
 * The boot check (instrumentation.ts): every setting is read and checked before the server answers anything. A
 * production server (`next start`, a serverless cold start) exits with the exact problems; `next dev` keeps running so
 * the message stays on screen, and every page and route answers the same words until the environment is fixed.
 */
import { EnvError, readEnv } from "./env";

/** On Vercel no file outlives a request, so sign-ins need the shared table (lib/server/refresh-store.ts). */
export function storageProblems(source: Record<string, string | undefined> = process.env): string[] {
  if (!source.VERCEL) return [];
  return ["REFRESH_STATE_TABLE", "REFRESH_STATE_REGION"]
    .filter(name => !source[name]?.trim())
    .map(name => `${name} is not set. On Vercel, sign-ins are kept in a DynamoDB table: set REFRESH_STATE_TABLE, REFRESH_STATE_REGION and REFRESH_STATE_ROLE_ARN.`);
}

export function checkAtBoot(): void {
  try {
    const env = readEnv();
    const storage = storageProblems();
    if (storage.length) throw new EnvError(storage);
    console.log(`${env.appId}: ${env.publicUrl} signs Carbons in with ${env.accountsBackendUrl} and calls its service at ${env.backendUrl}`);
  } catch (error) {
    if (!(error instanceof EnvError)) throw error;
    console.error(`\n${error.message}\n`);
    if (process.env.NODE_ENV === "production") process.exit(1);
  }
}
