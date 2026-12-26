/** GET /interface-api/deck-format: the slide model and edit operations (docs/architecture.md). */
import { chapter, docsHeaders } from "@/lib/server/docs";

export const dynamic = "force-static";

export const GET = async () => new Response(await chapter("## The deck document", "## The service"), { headers: docsHeaders("text/markdown; charset=utf-8") });
