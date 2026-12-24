import { buttonVariants } from "fumadocs-ui/components/ui/button";
import { HomeLayout } from "fumadocs-ui/layouts/home";
import type { Metadata } from "next";
import Link from "next/link";
import { Screenshot } from "@/components/screenshot";
import { baseOptions } from "@/lib/layout.shared";
import { appName, basePath, docsRoute } from "@/lib/shared";

const description =
  "A macOS app for reading a coding agent's work before it goes anywhere. Comment on the lines that need it and send everything back in one message.";

export const metadata: Metadata = {
  title: { absolute: `${appName}: review what your agent changed` },
  description,
  alternates: { canonical: `${basePath}/` },
};

export default function Home() {
  return (
    <HomeLayout
      {...baseOptions()}
      links={[{ text: "Docs", url: docsRoute, active: "none" }]}
    >
      <div className="mx-auto w-full max-w-5xl px-4 pt-16 pb-12 sm:pt-24">
        <h1 className="text-4xl font-semibold tracking-tight text-balance sm:text-5xl">
          Review what your agent changed
        </h1>
        <p className="mt-5 max-w-xl text-lg text-pretty text-fd-muted-foreground">
          {description}
        </p>
        <div className="mt-8 flex flex-wrap gap-3">
          <Link
            href={`${docsRoute}/install`}
            className={buttonVariants({
              variant: "primary",
              className: "px-4 py-2.5",
            })}
          >
            Install Reviu
          </Link>
          <Link
            href={docsRoute}
            className={buttonVariants({
              variant: "outline",
              className: "px-4 py-2.5",
            })}
          >
            Read the docs
          </Link>
        </div>
        <p className="mt-4 text-sm text-fd-muted-foreground">
          Open source, for macOS 13 or later. The interface is in Spanish.
        </p>
        <div className="mt-10">
          <Screenshot
            name="changes"
            alt="Reviu with a diff open and a comment saved under a changed line"
          />
        </div>
      </div>
    </HomeLayout>
  );
}
