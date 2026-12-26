/** GET /interface-api/protocol: collaboration and response formats (docs/architecture.md). */
import { chapter, docsHeaders } from "@/lib/server/docs";

export const dynamic = "force-static";

export const GET = async () => new Response(await chapter("## The service", "## Converter sidecar"), { headers: docsHeaders("text/markdown; charset=utf-8") });
