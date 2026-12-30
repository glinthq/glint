// TypeScript errors: each line below is one kind of message.
type Big = { a: string; b: number; c: boolean; d: { e: string; g: { h: string } } };
declare function load(): Promise<Big>;
declare const big: { a1: string; a2: string; a3: string; a4: string; a5: string; a6: string; a7: string; a8: string; a9: string; a10: string; a11: string; a12: string; a13: string; a14: string; a15: string; a16: string; a17: string; a18: string; a19: string; a20: string; a21: string; a22: string; a23: string; a24: string; a25: string; a26: string; a27: string; a28: string; a29: string; a30: string; a31: string; a32: string; a33: string; a34: string; a35: string; a36: string; a37: string; a38: string; a39: string; a40: string; f(x: (y: { deep: { deeper: string } }) => void): void };
declare function takes(cb: (value: string, index: number) => Promise<void>): void;
declare function over(x: string): void;
declare function over(x: boolean): void;
interface Props { label: string; variant: "primary" | "secondary" | "ghost" | "outline" | "link" | "destructive" }

takes((value: number) => value);
const promised: Promise<{ a: number; d: { g: { h: number } } }> = load();
const props: Props = { label: "x", variant: "danger" };
const obj = { a: 1 };
obj.b;
import { nothing } from "./missing";
undefinedName;
over(1);
function implicit(x) {}
if (1 === (2 as 2)) {}
const indexed = obj["x"];
const n: number = big;
const quoted: "it's" = "nope";
const templated: () => void = 1 as unknown as `pre-${string}`;
const partial: Big = { a: "x", b: 1 };
