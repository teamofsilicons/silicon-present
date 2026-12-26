/** GET /openapi.json: the API's OpenAPI reference (docs/openapi.json). The backend serves it too. */
import { docsHeaders, openapi } from "@/lib/server/docs";

export const dynamic = "force-static";

export const GET = async () => new Response(await openapi(), { headers: docsHeaders("application/json") });
