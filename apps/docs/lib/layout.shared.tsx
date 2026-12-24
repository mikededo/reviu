import type { BaseLayoutProps } from "fumadocs-ui/layouts/shared";
import { Brand } from "@/components/brand";
import { repository } from "./shared";

export function baseOptions(): BaseLayoutProps {
  return { nav: { title: <Brand /> }, githubUrl: repository };
}
