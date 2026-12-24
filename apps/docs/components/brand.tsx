import { appName } from "@/lib/shared";

export function Brand() {
  return (
    <>
      <svg viewBox="0 0 24 24" className="size-4.5 text-brand" aria-hidden>
        <circle
          cx="12"
          cy="12"
          r="9.5"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
        />
        <path d="M12 5.5a6.5 6.5 0 0 1 0 13Z" fill="currentColor" />
      </svg>
      {appName}
    </>
  );
}
