// Install Playwright and its Chromium browser, then run this file from any directory.
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
const { chromium } = createRequire(import.meta.url)("playwright");
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH });
try {
  const page = await browser.newPage();
  await page.emulateMedia({ media: "print" });
  await page.goto(new URL("index.html", import.meta.url).href);
  await page.evaluate(async () => {
    await document.fonts.ready;
    await Promise.all(Array.from(document.images, image => image.decode()));
    if (document.body.innerHTML.includes("<!--TABLE:")) throw Error("Unbuilt tables");
  });
  await page.pdf({
    path: fileURLToPath(new URL("../../QENLO-BENCHMARK-PAPER.pdf", import.meta.url)),
    printBackground: true, preferCSSPageSize: true, tagged: true, outline: true,
  });
} finally {
  await browser.close();
}
