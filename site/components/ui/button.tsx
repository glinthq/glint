// shadcn's Button, as V2 draws it: only `buttonVariants`, put on links. The pill and ghost
// rules are in app/globals.css, sized and rounded by the style the visitor picks.
import { cva, type VariantProps } from "class-variance-authority";

export const buttonVariants = cva("", {
  variants: {
    variant: {
      default: "pill",
      ghost: "ghost",
    },
  },
  defaultVariants: { variant: "default" },
});

export type ButtonVariants = VariantProps<typeof buttonVariants>;
