/** GET /interface-api: the guide to Present's API (docs/interface-api.html). */
import { docsHeaders, guide } from "@/lib/server/docs";

export const dynamic = "force-static";

export const GET = async () => new Response(await guide(), { headers: docsHeaders("text/html; charset=utf-8") });
