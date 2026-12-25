/**
 * GET /og.png: the app's Open Graph image (1200 by 630): the mark and name, the landing page's headline in Allo with its
 * second line blue, the tagline, and the command that installs it. Everything comes from lib/app.config.ts, so it is
 * drawn once at build time. Allo is read from assets/og (TrueType: next/og cannot read the site's WOFF2 files; SIL OFL 1.1).
 */
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { ImageResponse } from "next/og";
import { appConfig } from "@/lib/app.config";
import { markSvg, svgDataUri } from "@/lib/brand-svg";

export const dynamic = "force-static";

const INK = "#1B1B1B";
const SECONDARY = "#505050";
const BORDER = "#E2E2E2";
const BLUE = "#3460F0";

const fonts = (async () => {
  const dir = join(process.cwd(), "assets", "og");
  const [regular, medium] = await Promise.all(["Allo-Regular.ttf", "Allo-Medium.ttf"].map(name => readFile(join(dir, name))));
  return [
    { name: "Allo", data: regular, weight: 400 as const, style: "normal" as const },
    { name: "Allo", data: medium, weight: 500 as const, style: "normal" as const },
  ];
})();

const clip = (text: string, max: number) => (text.length <= max ? text : `${text.slice(0, max - 1).trimEnd()}…`);

export async function GET() {
  const [first, second] = appConfig.landing.headline.split(/ (?=and )/);
  return new ImageResponse(
    (
      <div style={{ width: "100%", height: "100%", display: "flex", flexDirection: "column", padding: "64px 76px", backgroundColor: "#FFFFFF", color: INK, fontFamily: "Allo", fontWeight: 500 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 18, fontSize: 34, letterSpacing: -0.4 }}>
          {/* eslint-disable-next-line @next/next/no-img-element -- next/og draws plain elements */}
          <img src={svgDataUri(markSvg())} width={56} height={56} alt="" />
          <span>{[appConfig.brandPrefix, appConfig.name].filter(Boolean).join(" ")}</span>
        </div>
        <div style={{ display: "flex", flexDirection: "column", marginTop: 64, fontSize: 92, letterSpacing: -2.8, lineHeight: 1.04 }}>
          <span>{first}</span>
          {second ? <span style={{ color: BLUE }}>{second}</span> : null}
        </div>
        <div style={{ display: "flex", marginTop: 26, fontSize: 28, fontWeight: 400, color: SECONDARY, lineHeight: 1.4 }}>{clip(appConfig.tagline, 110)}</div>
        <div style={{ display: "flex", marginTop: "auto" }}>
          <div style={{ display: "flex", gap: 14, padding: "14px 22px", border: `1.5px solid ${BORDER}`, borderRadius: 12, fontSize: 26 }}>
            <span style={{ color: BLUE }}>$</span>
            <span>{`silicon-apps install ${appConfig.appId}`}</span>
          </div>
        </div>
      </div>
    ),
    { width: 1200, height: 630, fonts: await fonts, headers: { "Cache-Control": "public, max-age=3600, stale-while-revalidate=86400" } },
  );
}
