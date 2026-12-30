// shadcn's Badge: 24 px tall in every style, its corners the style's chip radius.
import { cn } from "@/lib/utils";

export function Badge({ className, ...props }: React.ComponentProps<"span">) {
  return <span data-slot="badge" className={cn("badge", className)} {...props} />;
}
