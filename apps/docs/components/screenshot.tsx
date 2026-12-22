import { basePath } from "@/lib/shared";

type Screenshot = "changes" | "guide" | "comments" | "home";

export function Screenshot({ name, alt }: { name: Screenshot; alt: string }) {
  const file = (theme: string) =>
    `${basePath}/screenshots/${name}-${theme}.webp`;
  return (
    <span className="not-prose my-6 block overflow-hidden rounded-lg border">
      <img
        src={file("light")}
        alt={alt}
        width={2200}
        height={1440}
        className="dark:hidden"
      />
      <img
        src={file("dark")}
        alt={alt}
        width={2200}
        height={1440}
        className="hidden dark:block"
      />
    </span>
  );
}
