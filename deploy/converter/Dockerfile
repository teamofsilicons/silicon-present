# The converter (renderer/) as its own ARM image: Node, a headless Chromium, Poppler, ffmpeg and fonts. Build it from the root of
# the repository: docker build -f deploy/converter/Dockerfile .
# LibreOffice is missing on purpose until it can run in a box of its own here: bubblewrap, which the server before used, is refused
# in a normal container. Without it the converter answers 501 for .ppt, .odp and .key, and never opens them unprotected.
FROM node:24-trixie-slim
WORKDIR /app
ENV PLAYWRIGHT_BROWSERS_PATH=/browsers
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY web/package.json web/
COPY packages/deck/package.json packages/deck/
COPY packages/render/package.json packages/render/
COPY renderer/package.json renderer/
RUN npm install --global pnpm@10.33.0 \
 && pnpm install --frozen-lockfile --ignore-scripts --prod --filter "@silicon-present/renderer..." \
 && apt-get update \
 && apt-get install -y --no-install-recommends poppler-utils ffmpeg fontconfig fonts-dejavu-core fonts-liberation fonts-noto-core fonts-noto-color-emoji \
 && renderer/node_modules/.bin/playwright install --with-deps --only-shell chromium \
 && rm -rf /var/lib/apt/lists/* /root/.cache /root/.npm /root/.local
COPY packages packages
COPY renderer renderer
WORKDIR /app/renderer
ENV NODE_ENV=production HOME=/tmp CONVERTER_HOST=0.0.0.0 CONVERTER_PORT=8080 CONVERTER_TMP=/tmp CONVERTER_STOP_WAIT_SECONDS=5 \
    SOFFICE_PATH=/usr/bin/soffice PDFTOPPM_PATH=/usr/bin/pdftoppm PDFTOTEXT_PATH=/usr/bin/pdftotext PDFTOCAIRO_PATH=/usr/bin/pdftocairo \
    PDFINFO_PATH=/usr/bin/pdfinfo FFMPEG_PATH=/usr/bin/ffmpeg
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["node", "--import", "tsx", "src/server.ts"]
