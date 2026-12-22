import type { Metadata } from "next";
import { basePath, docsRoute } from "@/lib/shared";

const target = `${basePath}${docsRoute}/`;

export const metadata: Metadata = { alternates: { canonical: target } };

export default function RedirectToDocs() {
  return (
    <>
      <meta httpEquiv="refresh" content={`0; url=${target}`} />
      <a href={target}>Reviu documentation</a>
    </>
  );
}
