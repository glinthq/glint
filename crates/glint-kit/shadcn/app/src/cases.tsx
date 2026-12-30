// What is measured. A part is an element with `data-part`; what it says is a box of 40 px (`Say`),
// so that no width depends on how letters are drawn. `tests/cases.rs` draws the same with the kit
// and gives its parts the same names.
import { useEffect, useRef, type ComponentProps, type ReactNode } from "react"
import { CopyIcon, FileIcon, InfoIcon, SearchIcon } from "lucide-react"
import { toast as say } from "sonner"

import * as C from "@/ui/context-menu"
import * as D from "@/ui/dropdown-menu"
import * as Cmd from "@/ui/command"
import * as Ac from "@/ui/accordion"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/ui/tabs"
import * as Al from "@/ui/alert"
import * as A from "@/ui/alert-dialog"
import { AspectRatio } from "@/ui/aspect-ratio"
import * as At from "@/ui/attachment"
import * as Av from "@/ui/avatar"
import { Badge } from "@/ui/badge"
import * as Br from "@/ui/breadcrumb"
import * as B from "@/ui/bubble"
import { Button } from "@/ui/button"
import { charts } from "@/charts"
import { Calendar } from "@/ui/calendar"
import * as Cs from "@/ui/carousel"
import * as G from "@/ui/button-group"
import * as Cd from "@/ui/card"
import { Checkbox } from "@/ui/checkbox"
import * as Cb from "@/ui/code-block"
import * as Co from "@/ui/collapsible"
import * as Cx from "@/ui/combobox"
import * as Dlg from "@/ui/dialog"
import * as Dr from "@/ui/drawer"
import * as E from "@/ui/empty"
import * as F from "@/ui/field"
import * as H from "@/ui/hover-card"
import { Input } from "@/ui/input"
import * as I from "@/ui/input-group"
import * as O from "@/ui/input-otp"
import * as It from "@/ui/item"
import { Kbd, KbdGroup } from "@/ui/kbd"
import { Label } from "@/ui/label"
import * as Mk from "@/ui/marker"
import * as Mb from "@/ui/menubar"
import * as Ms from "@/ui/message"
import * as Sc from "@/ui/message-scroller"
import * as N from "@/ui/native-select"
import * as Nv from "@/ui/navigation-menu"
import * as Pg from "@/ui/pagination"
import * as P from "@/ui/popover"
import * as Pr from "@/ui/progress"
import * as Q from "@/ui/questionnaire"
import { RadioGroup, RadioGroupItem } from "@/ui/radio-group"
import * as Rz from "@/ui/resizable"
import * as Sa from "@/ui/scroll-area"
import * as S from "@/ui/select"
import { Separator } from "@/ui/separator"
import * as Sh from "@/ui/sheet"
import * as Sb from "@/ui/sidebar"
import { Skeleton } from "@/ui/skeleton"
import { Slider } from "@/ui/slider"
import { Toaster as Sonner } from "@/ui/sonner"
import { Spinner } from "@/ui/spinner"
import { Switch } from "@/ui/switch"
import * as Ta from "@/ui/table"
import { Textarea } from "@/ui/textarea"
import { createToastManager, Toaster } from "@/ui/toast"
import { Toggle } from "@/ui/toggle"
import { ToggleGroup, ToggleGroupItem } from "@/ui/toggle-group"
import * as T from "@/ui/tooltip"
import * as Tr from "@/ui/trace"

/** What a hand does before the case is measured. */
type Act = { hover?: string; focus?: string; open?: string; at?: [number, number]; keys?: string[] }
type Case = { draw: () => ReactNode; act?: Act }

const Say = ({ part }: { part: string }) => (
  <span data-part={part} data-text="" style={{ display: "block", width: 40, flex: "none" }}>
    Words
  </span>
)

const at = { position: "absolute", left: 40, top: 40, width: 200 } as const

/** The three menus have the same parts under three names. */
function menus(kind: "dropdown" | "context" | "menubar"): Record<string, Case> {
  const M =
    kind === "dropdown"
      ? {
          Content: D.DropdownMenuContent, Label: D.DropdownMenuLabel, Group: D.DropdownMenuGroup,
          Item: D.DropdownMenuItem, Checkbox: D.DropdownMenuCheckboxItem, RadioGroup: D.DropdownMenuRadioGroup,
          Radio: D.DropdownMenuRadioItem, Separator: D.DropdownMenuSeparator, Shortcut: D.DropdownMenuShortcut,
          Sub: D.DropdownMenuSub, SubTrigger: D.DropdownMenuSubTrigger, SubContent: D.DropdownMenuSubContent,
        }
      : kind === "menubar"
      ? {
          Content: Mb.MenubarContent, Label: Mb.MenubarLabel, Group: Mb.MenubarGroup,
          Item: Mb.MenubarItem, Checkbox: Mb.MenubarCheckboxItem, RadioGroup: Mb.MenubarRadioGroup,
          Radio: Mb.MenubarRadioItem, Separator: Mb.MenubarSeparator, Shortcut: Mb.MenubarShortcut,
          Sub: Mb.MenubarSub, SubTrigger: Mb.MenubarSubTrigger, SubContent: Mb.MenubarSubContent,
        }
      : {
          Content: C.ContextMenuContent, Label: C.ContextMenuLabel, Group: C.ContextMenuGroup,
          Item: C.ContextMenuItem, Checkbox: C.ContextMenuCheckboxItem, RadioGroup: C.ContextMenuRadioGroup,
          Radio: C.ContextMenuRadioItem, Separator: C.ContextMenuSeparator, Shortcut: C.ContextMenuShortcut,
          Sub: C.ContextMenuSub, SubTrigger: C.ContextMenuSubTrigger, SubContent: C.ContextMenuSubContent,
        }
  const name = kind === "menubar" ? "menubar" : `${kind}-menu`
  const menu = (children: ReactNode) =>
    kind === "dropdown" ? (
      <D.DropdownMenu open modal={false}>
        <D.DropdownMenuTrigger data-part="trigger" style={{ ...at, height: 28 }} />
        <D.DropdownMenuContent data-part="content" data-root="" style={{ width: 200 }}>
          {children}
        </D.DropdownMenuContent>
      </D.DropdownMenu>
    ) : kind === "menubar" ? (
      <Mb.MenubarMenu open modal={false}>
        <Mb.MenubarTrigger data-part="trigger" style={{ ...at, height: 28 }} />
        <Mb.MenubarContent data-part="content" data-root="" style={{ width: 200 }}>
          {children}
        </Mb.MenubarContent>
      </Mb.MenubarMenu>
    ) : (
      <C.ContextMenu>
        <C.ContextMenuTrigger data-part="trigger" style={{ ...at, height: 28 }} />
        <C.ContextMenuContent data-part="content" data-root="" style={{ width: 200 }}>
          {children}
        </C.ContextMenuContent>
      </C.ContextMenu>
    )
  const open = kind === "context" ? "trigger" : undefined
  const rows: Record<string, () => ReactNode> = {
    item: () => (
      <M.Item data-part="item">
        <CopyIcon data-part="item-icon" />
        <Say part="item-text" />
        <M.Shortcut>
          <Say part="item-key" />
        </M.Shortcut>
      </M.Item>
    ),
    destructive: () => (
      <M.Item data-part="destructive" variant="destructive">
        <CopyIcon data-part="destructive-icon" />
        <Say part="destructive-text" />
      </M.Item>
    ),
    checkbox: () => (
      <M.Checkbox data-part="checkbox" checked>
        <Say part="checkbox-text" />
      </M.Checkbox>
    ),
    radio: () => (
      <M.RadioGroup value="a">
        <M.Radio data-part="radio" value="a">
          <Say part="radio-text" />
        </M.Radio>
      </M.RadioGroup>
    ),
    sub: () => (
      <M.Sub>
        <M.SubTrigger data-part="sub">
          <Say part="sub-text" />
        </M.SubTrigger>
        <M.SubContent data-part="sub-content" style={{ width: 120 }}>
          <M.Item data-part="sub-item">
            <Say part="sub-item-text" />
          </M.Item>
        </M.SubContent>
      </M.Sub>
    ),
  }
  const all: Record<string, Case> = {
    [name]: {
      act: { open },
      draw: () =>
        menu(
          <>
            <M.Group>
              <M.Label data-part="label">
                <Say part="label-text" />
              </M.Label>
              {rows.item()}
              <M.Item data-part="inset" inset>
                <Say part="inset-text" />
              </M.Item>
            </M.Group>
            <M.Separator data-part="separator" />
            {rows.destructive()}
            <M.Item data-part="disabled" disabled>
              <Say part="disabled-text" />
            </M.Item>
            {rows.checkbox()}
            <M.Checkbox data-part="unchecked" checked={false}>
              <Say part="unchecked-text" />
            </M.Checkbox>
            {rows.radio()}
            {rows.sub()}
            <M.Group>
              <M.Label data-part="label-inset" inset>
                <Say part="label-inset-text" />
              </M.Label>
            </M.Group>
          </>,
        ),
    },
  }
  for (const [row, draw] of Object.entries(rows)) {
    all[`${name}/${row}-highlighted`] = { act: { open, hover: row }, draw: () => menu(draw()) }
  }
  return all
}

const command = (more?: ReactNode) => (
  <Cmd.Command data-part="command" data-root="" value="two" style={{ ...at, width: 300, height: 320 }}>
    <Cmd.CommandInput data-part="input" placeholder="Words" />
    <Cmd.CommandList data-part="list">
      {more ?? (
        <>
          <Cmd.CommandGroup data-part="group" heading={<Say part="heading-text" />}>
            <Cmd.CommandItem data-part="item" value="one">
              <FileIcon data-part="item-icon" />
              <Say part="item-text" />
            </Cmd.CommandItem>
            <Cmd.CommandItem data-part="selected" value="two">
              <FileIcon data-part="selected-icon" />
              <Say part="selected-text" />
              <Cmd.CommandShortcut>
                <Say part="selected-key" />
              </Cmd.CommandShortcut>
            </Cmd.CommandItem>
            <Cmd.CommandItem data-part="checked" value="three" data-checked>
              <Say part="checked-text" />
            </Cmd.CommandItem>
          </Cmd.CommandGroup>
          <Cmd.CommandSeparator data-part="separator" />
          <Cmd.CommandGroup data-part="second-group">
            <Cmd.CommandItem data-part="disabled" value="four" disabled>
              <Say part="disabled-text" />
              <Cmd.CommandShortcut>
                <Say part="disabled-key" />
              </Cmd.CommandShortcut>
            </Cmd.CommandItem>
          </Cmd.CommandGroup>
        </>
      )}
    </Cmd.CommandList>
  </Cmd.Command>
)

function tabs(variant: "default" | "line", orientation: "horizontal" | "vertical", act?: Act): Case {
  return {
    act,
    draw: () => (
      <Tabs defaultValue="a" orientation={orientation} data-part="tabs" data-root="" style={at}>
        <TabsList variant={variant} data-part="list">
          <TabsTrigger value="a" data-part="active">
            <Say part="active-text" />
          </TabsTrigger>
          <TabsTrigger value="b" data-part="rest">
            <FileIcon data-icon="inline-start" data-part="rest-icon" />
            <Say part="rest-text" />
          </TabsTrigger>
          <TabsTrigger value="c" data-part="disabled" disabled>
            <Say part="disabled-text" />
            <FileIcon data-icon="inline-end" data-part="disabled-icon" />
          </TabsTrigger>
        </TabsList>
        <TabsContent value="a" data-part="content">
          <Say part="content-text" />
        </TabsContent>
      </Tabs>
    ),
  }
}

const variants = ["default", "outline", "secondary", "ghost", "destructive", "link"] as const
const sizes = ["default", "xs", "sm", "lg"] as const
const squares = ["icon", "icon-xs", "icon-sm", "icon-lg"] as const
type Variant = (typeof variants)[number]

/** Buttons in a column: every one has its own words, so its own names. */
const buttons = (children: ReactNode) => (
  <div data-part="buttons" data-root="" style={{ ...at, display: "flex", flexDirection: "column", alignItems: "flex-start", gap: 8 }}>
    {children}
  </div>
)
const everyVariant = (props: object) =>
  buttons(
    variants.map((variant) => (
      <Button key={variant} variant={variant} data-part={variant} {...props}>
        <Say part={`${variant}-text`} />
      </Button>
    )),
  )
function button(): Record<string, Case> {
  const all: Record<string, Case> = {
    button: { draw: () => everyVariant({}) },
    "button/disabled": { draw: () => everyVariant({ disabled: true }) },
    "button/open": { draw: () => everyVariant({ "aria-expanded": true }) },
    "button/invalid": { draw: () => everyVariant({ "aria-invalid": true }) },
  }
  for (const size of squares) {
    all[`button/size-${size}`] = {
      draw: () =>
        buttons(
          <Button size={size} data-part="square">
            <FileIcon />
          </Button>,
        ),
    }
  }
  for (const size of sizes) {
    all[`button/size-${size}`] = {
      draw: () =>
        buttons(
          <>
            <Button size={size} data-part="plain">
              <Say part="plain-text" />
            </Button>
            <Button size={size} data-part="start">
              <FileIcon data-icon="inline-start" />
              <Say part="start-text" />
            </Button>
            <Button size={size} data-part="end">
              <Say part="end-text" />
              <CopyIcon data-icon="inline-end" />
            </Button>
          </>,
        ),
    }
  }
  for (const variant of variants) {
    const one = () =>
      buttons(
        <Button variant={variant as Variant} data-part="rest">
          <Say part="rest-text" />
        </Button>,
      )
    all[`button/${variant}-hover`] = { act: { hover: "rest" }, draw: one }
    all[`button/${variant}-focus`] = { act: { focus: "rest" }, draw: one }
  }
  return all
}

const dialog = (
  <Dlg.Dialog open modal={false}>
    <Dlg.DialogContent data-part="content" data-root="" initialFocus={false}>
      <Dlg.DialogHeader data-part="header">
        <Dlg.DialogTitle>
          <Say part="title-text" />
        </Dlg.DialogTitle>
        <Dlg.DialogDescription>
          <Say part="description-text" />
        </Dlg.DialogDescription>
      </Dlg.DialogHeader>
      <Say part="body-text" />
      <Dlg.DialogFooter data-part="footer">
        <Button variant="outline" data-part="cancel">
          <Say part="cancel-text" />
        </Button>
        <Button data-part="ok">
          <Say part="ok-text" />
        </Button>
      </Dlg.DialogFooter>
    </Dlg.DialogContent>
  </Dlg.Dialog>
)

const alert = (size: "default" | "sm", media: boolean) => (
  <A.AlertDialog open>
    <A.AlertDialogContent size={size} data-part="content" data-root="" initialFocus={false}>
      <A.AlertDialogHeader data-part="header">
        {media && (
          <A.AlertDialogMedia data-part="media">
            <FileIcon />
          </A.AlertDialogMedia>
        )}
        <A.AlertDialogTitle>
          <Say part="title-text" />
        </A.AlertDialogTitle>
        <A.AlertDialogDescription>
          <Say part="description-text" />
          {/* As long as a description is: a column of the grid is as wide as what is in it. */}
          {size === "default" && (
            <span style={{ display: "block", height: 0, overflow: "hidden" }}>{"words ".repeat(20)}</span>
          )}
        </A.AlertDialogDescription>
      </A.AlertDialogHeader>
      <A.AlertDialogFooter data-part="footer">
        <A.AlertDialogCancel data-part="cancel">
          <Say part="cancel-text" />
        </A.AlertDialogCancel>
        <A.AlertDialogAction data-part="ok">
          <Say part="ok-text" />
        </A.AlertDialogAction>
      </A.AlertDialogFooter>
    </A.AlertDialogContent>
  </A.AlertDialog>
)

/** `Toaster` draws its toasts by itself: their parts get their names once they stand. */
function Toasts({ kinds }: { kinds: (string | undefined)[] }) {
  useEffect(() => {
    const toasts = [...kinds].reverse()
    toasts.forEach((type, ix) => {
      const front = ix === toasts.length - 1
      manager.add({
        type,
        title: <Say part={front ? "title-text" : `title-text-${ix}`} />,
        description: <Say part={front ? "description-text" : `description-text-${ix}`} />,
        timeout: 0,
        actionProps: front ? { children: <Say part="action-text" /> } : undefined,
      })
    })
    const named = setInterval(() => {
      const cards = document.querySelectorAll<HTMLElement>('[data-slot="toast"]')
      cards.forEach((card, ix) => {
        card.dataset.part = ["content", "second", "third"][ix]
        if (ix > 0) return
        card.dataset.root = ""
        for (const slot of ["icon", "action", "close"]) {
          const part = card.querySelector<HTMLElement>(`[data-slot="toast-${slot}"]`)
          if (part) part.dataset.part = slot
        }
        const wheel = card.querySelector<SVGElement>(".animate-spin")
        if (wheel) wheel.style.animation = "none"
      })
    }, 30)
    return () => clearInterval(named)
  }, [])
  return <Toaster toastManager={manager}>{null}</Toaster>
}
const manager = createToastManager()

const trigger = { position: "absolute", left: 300, top: 250, width: 100, height: 28 } as const
const tooltip = (side: "top" | "bottom" | "left" | "right") => (
  <T.TooltipProvider>
    <T.Tooltip open>
      <T.TooltipTrigger data-part="trigger" style={trigger} />
      <T.TooltipContent side={side} data-part="content" data-root="">
        <Say part="content-text" />
      </T.TooltipContent>
    </T.Tooltip>
  </T.TooltipProvider>
)

/** Controls in a column, 12 px apart: a ring of one does not reach the next. */
const column = (children: ReactNode, width = 300) => (
  <div data-part="root" data-root="" style={{ ...at, width, display: "flex", flexDirection: "column", alignItems: "flex-start", gap: 12 }}>
    {children}
  </div>
)

const toggles = (props: object) =>
  column(
    <>
      <Toggle data-part="default" {...props}>
        <Say part="default-text" />
      </Toggle>
      <Toggle data-part="outline" variant="outline" {...props}>
        <Say part="outline-text" />
      </Toggle>
    </>,
  )
function toggle(): Record<string, Case> {
  const all: Record<string, Case> = {
    toggle: { draw: () => toggles({}) },
    "toggle/pressed": { draw: () => toggles({ pressed: true }) },
    "toggle/disabled": { draw: () => toggles({ disabled: true }) },
    "toggle/invalid": { draw: () => toggles({ "aria-invalid": true }) },
  }
  for (const size of ["default", "sm", "lg"] as const) {
    all[`toggle/size-${size}`] = {
      draw: () =>
        column(
          <>
            <Toggle size={size} data-part="square">
              <SearchIcon />
            </Toggle>
            <Toggle size={size} data-part="start">
              <FileIcon data-icon="inline-start" />
              <Say part="start-text" />
            </Toggle>
            <Toggle size={size} data-part="end" variant="outline">
              <Say part="end-text" />
              <CopyIcon data-icon="inline-end" />
            </Toggle>
          </>,
        ),
    }
  }
  for (const variant of ["default", "outline"] as const) {
    const one = () =>
      column(
        <Toggle variant={variant} data-part="rest">
          <Say part="rest-text" />
        </Toggle>,
      )
    all[`toggle/${variant}-hover`] = { act: { hover: "rest" }, draw: one }
    all[`toggle/${variant}-focus`] = { act: { focus: "rest" }, draw: one }
  }
  return all
}

function badge(): Record<string, Case> {
  const all: Record<string, Case> = {}
  for (const state of ["", "/invalid"]) {
    all[`badge${state}`] = {
      draw: () =>
        column(
          variants.map((variant) => (
            <Badge key={variant} variant={variant} data-part={variant} aria-invalid={state ? true : undefined}>
              <Say part={`${variant}-text`} />
            </Badge>
          )),
        ),
    }
  }
  all["badge/icons"] = {
    draw: () =>
      column(
        <>
          <Badge data-part="start">
            <FileIcon data-icon="inline-start" />
            <Say part="start-text" />
          </Badge>
          <Badge data-part="end" variant="outline">
            <Say part="end-text" />
            <CopyIcon data-icon="inline-end" />
          </Badge>
        </>,
      ),
  }
  for (const variant of variants) {
    const one = () =>
      column(
        <Badge variant={variant} data-part="rest" render={<a href="#" />}>
          <Say part="rest-text" />
        </Badge>,
      )
    all[`badge/${variant}-hover`] = { act: { hover: "rest" }, draw: one }
    all[`badge/${variant}-focus`] = { act: { focus: "rest" }, draw: one }
  }
  return all
}

const picture =
  "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' height='8'%3E%3Crect width='8' height='8' fill='gray'/%3E%3C/svg%3E"
const avatar = (size: "default" | "sm" | "lg") =>
  column(
    <>
      <Av.Avatar size={size} data-part="avatar">
        <Av.AvatarFallback data-part="fallback">
          <Say part="fallback-text" />
        </Av.AvatarFallback>
        <Av.AvatarBadge data-part="badge">
          <FileIcon />
        </Av.AvatarBadge>
      </Av.Avatar>
      <Av.Avatar size={size} data-part="pictured">
        <Av.AvatarImage data-part="image" src={picture} />
      </Av.Avatar>
      <Av.AvatarGroup data-part="group">
        <Av.Avatar size={size} data-part="first">
          <Av.AvatarFallback data-part="first-letters" />
        </Av.Avatar>
        <Av.Avatar size={size} data-part="second">
          <Av.AvatarFallback data-part="second-letters" />
        </Av.Avatar>
        <Av.AvatarGroupCount data-part="count">
          <Say part="count-text" />
        </Av.AvatarGroupCount>
        <Av.AvatarGroupCount data-part="count-icon">
          <FileIcon />
        </Av.AvatarGroupCount>
      </Av.AvatarGroup>
    </>,
  )

const buttonGroup = (orientation: "horizontal" | "vertical") => (
  <div data-part="root" data-root="" style={{ ...at, width: 300, display: "flex", flexDirection: "column", alignItems: "flex-start" }}>
    <G.ButtonGroup orientation={orientation} data-part="group">
      <Button variant="outline" data-part="first">
        <Say part="first-text" />
      </Button>
      <Button variant="outline" data-part="middle">
        <Say part="middle-text" />
      </Button>
      <Button variant="outline" data-part="last">
        <Say part="last-text" />
      </Button>
    </G.ButtonGroup>
  </div>
)
const parted = (orientation: "horizontal" | "vertical") => (
  <div data-part="root" data-root="" style={{ ...at, width: 300, display: "flex", flexDirection: "column", alignItems: "flex-start" }}>
    <G.ButtonGroup orientation={orientation} data-part="group">
      <Button variant="secondary" data-part="first">
        <Say part="first-text" />
      </Button>
      <G.ButtonGroupSeparator
        orientation={orientation === "horizontal" ? "vertical" : "horizontal"}
        data-part="separator"
      />
      <Button variant="secondary" data-part="last">
        <Say part="last-text" />
      </Button>
    </G.ButtonGroup>
  </div>
)

const alertBox = (variant: "default" | "destructive", more: boolean) =>
  column(
    <Al.Alert variant={variant} data-part="alert">
      {more && <FileIcon />}
      <Al.AlertTitle>
        <Say part="title-text" />
      </Al.AlertTitle>
      <Al.AlertDescription>
        <Say part="description-text" />
      </Al.AlertDescription>
      {more && (
        <Al.AlertAction data-part="action">
          <Button size="xs" data-part="button">
            <Say part="button-text" />
          </Button>
        </Al.AlertAction>
      )}
    </Al.Alert>,
  )

const card = (size: "default" | "sm", whole: boolean) =>
  column(
    <Cd.Card size={size} data-part="card" style={{ width: 300 }}>
      <Cd.CardHeader data-part="header">
        <Cd.CardTitle>
          <Say part="title-text" />
        </Cd.CardTitle>
        {whole && (
          <>
            <Cd.CardDescription>
              <Say part="description-text" />
            </Cd.CardDescription>
            <Cd.CardAction data-part="action">
              <Say part="action-text" />
            </Cd.CardAction>
          </>
        )}
      </Cd.CardHeader>
      <Cd.CardContent data-part="body">
        <Say part="body-text" />
      </Cd.CardContent>
      {whole && (
        <Cd.CardFooter data-part="footer">
          <Say part="footer-text" />
        </Cd.CardFooter>
      )}
    </Cd.Card>,
  )

const empty = (variant: "default" | "icon") =>
  column(
    <E.Empty data-part="empty">
      <E.EmptyHeader data-part="header">
        <E.EmptyMedia variant={variant} data-part="media">
          <FileIcon />
        </E.EmptyMedia>
        <E.EmptyTitle>
          <Say part="title-text" />
        </E.EmptyTitle>
        <E.EmptyDescription>
          <Say part="description-text" />
        </E.EmptyDescription>
      </E.EmptyHeader>
      <E.EmptyContent data-part="content">
        <Say part="content-text" />
        <Say part="more-text" />
      </E.EmptyContent>
    </E.Empty>,
  )

/** What is drawn off and on, in every size. */
const checkboxes = (props: object) =>
  column(
    <>
      <Checkbox data-part="off" {...props} />
      <Checkbox data-part="on" checked {...props} />
    </>,
  )
const switches = (props: object) =>
  column(
    <>
      <Switch data-part="off" {...props} />
      <Switch data-part="on" checked {...props} />
      <Switch data-part="small-off" size="sm" {...props} />
      <Switch data-part="small-on" size="sm" checked {...props} />
    </>,
  )
const radios = (props: object) =>
  column(
    <RadioGroup data-part="group" value="on">
      <RadioGroupItem data-part="off" value="off" {...props} />
      <RadioGroupItem data-part="on" value="on" {...props} />
    </RadioGroup>,
  )

const controls: Record<string, Case> = {
  "button-group": { draw: () => buttonGroup("horizontal") },
  "button-group/vertical": { draw: () => buttonGroup("vertical") },
  "button-group/separator": { draw: () => parted("horizontal") },
  "button-group/vertical-separator": { draw: () => parted("vertical") },
  "button-group/text": {
    draw: () =>
      column(
        <G.ButtonGroup data-part="group">
          <G.ButtonGroup data-part="inner">
            <G.ButtonGroupText data-part="words">
              <FileIcon />
              <Say part="words-text" />
            </G.ButtonGroupText>
            <Button variant="outline" data-part="button">
              <Say part="button-text" />
            </Button>
          </G.ButtonGroup>
          <G.ButtonGroup data-part="other">
            <Button variant="outline" data-part="alone">
              <Say part="alone-text" />
            </Button>
          </G.ButtonGroup>
        </G.ButtonGroup>,
      ),
  },
  checkbox: { draw: () => checkboxes({}) },
  // In a field, as shadcn shows it: by itself a checkbox of Base UI is a `span`, which is never `:disabled`.
  "checkbox/disabled": { draw: () => <div className="group/field">{checkboxes({ disabled: true })}</div> },
  "checkbox/invalid": { draw: () => checkboxes({ "aria-invalid": true }) },
  "checkbox/off-focus": { act: { focus: "rest" }, draw: () => column(<Checkbox data-part="rest" />) },
  "checkbox/on-focus": { act: { focus: "rest" }, draw: () => column(<Checkbox data-part="rest" checked />) },
  switch: { draw: () => switches({}) },
  "switch/disabled": { draw: () => switches({ disabled: true }) },
  "switch/invalid": { draw: () => switches({ "aria-invalid": true }) },
  "switch/off-focus": { act: { focus: "rest" }, draw: () => column(<Switch data-part="rest" />) },
  "switch/on-focus": { act: { focus: "rest" }, draw: () => column(<Switch data-part="rest" checked />) },
  "radio-group": { draw: () => radios({}) },
  "radio-group/disabled": { draw: () => radios({ disabled: true }) },
  "radio-group/invalid": { draw: () => radios({ "aria-invalid": true }) },
  "radio-group/on-focus": {
    act: { focus: "rest" },
    draw: () =>
      column(
        <RadioGroup data-part="group" value="on">
          <RadioGroupItem data-part="rest" value="on" />
        </RadioGroup>,
      ),
  },
  "radio-group/off-focus": {
    act: { focus: "rest" },
    draw: () =>
      column(
        <RadioGroup data-part="group">
          <RadioGroupItem data-part="rest" value="off" />
        </RadioGroup>,
      ),
  },
  ...toggle(),
  ...badge(),
  avatar: { draw: () => avatar("default") },
  "avatar/sm": { draw: () => avatar("sm") },
  "avatar/lg": { draw: () => avatar("lg") },
  separator: { draw: () => column(<Separator data-part="separator" />) },
  "separator/vertical": {
    draw: () =>
      column(
        <div data-part="row" style={{ display: "flex", alignItems: "flex-start", height: 30, gap: 8 }}>
          <Say part="before-text" />
          <Separator orientation="vertical" data-part="separator" />
          <Say part="after-text" />
        </div>,
      ),
  },
  progress: {
    draw: () =>
      column(
        <Pr.Progress value={40} data-part="progress" style={{ width: 300 }}>
          <Pr.ProgressLabel>
            <Say part="label-text" />
          </Pr.ProgressLabel>
          <Pr.ProgressValue>{() => <Say part="value-text" />}</Pr.ProgressValue>
        </Pr.Progress>,
      ),
  },
  "progress/alone": {
    draw: () => column(<Pr.Progress value={75} data-part="progress" style={{ width: 300 }} />),
  },
  spinner: { draw: () => column(<Spinner data-part="wheel-own-icon" style={{ animation: "none" }} />) },
  empty: { draw: () => empty("default") },
  "empty/icon": { draw: () => empty("icon") },
  alert: { draw: () => alertBox("default", false) },
  "alert/whole": { draw: () => alertBox("default", true) },
  "alert/destructive": { draw: () => alertBox("destructive", false) },
  "alert/destructive-whole": { draw: () => alertBox("destructive", true) },
  card: { draw: () => card("default", false) },
  "card/whole": { draw: () => card("default", true) },
  "card/sm": { draw: () => card("sm", false) },
  "card/sm-whole": { draw: () => card("sm", true) },
  kbd: {
    draw: () =>
      column(
        <>
          <Kbd data-part="key">
            <Say part="key-text" />
          </Kbd>
          <KbdGroup data-part="keys">
            <Kbd data-part="empty-key" />
            <Kbd data-part="icon-key">
              <FileIcon />
            </Kbd>
          </KbdGroup>
        </>,
      ),
  },
  "kbd/tooltip": {
    draw: () => (
      <T.TooltipProvider>
        <T.Tooltip open>
          <T.TooltipTrigger data-part="trigger" style={trigger} />
          <T.TooltipContent data-part="content" data-root="">
            <Say part="content-text" />
            <Kbd data-part="key">
              <Say part="key-text" />
            </Kbd>
          </T.TooltipContent>
        </T.Tooltip>
      </T.TooltipProvider>
    ),
  },
}

/** A field with a placeholder, in a state. */
const input = (props: object) => column(<Input data-part="rest" placeholder="Words" {...props} />)
const textarea = (props: object) => column(<Textarea data-part="rest" placeholder="Words" {...props} />)

/** The frame of a field with what stands beside its text. */
const inputGroup = (props: object) =>
  column(
    <I.InputGroup data-part="group">
      <I.InputGroupInput data-part="rest" placeholder="Words" {...props} />
      <I.InputGroupAddon data-part="start">
        <SearchIcon />
        <I.InputGroupText>
          <Say part="start-text" />
        </I.InputGroupText>
      </I.InputGroupAddon>
      <I.InputGroupAddon align="inline-end" data-part="end">
        <Say part="end-text" />
      </I.InputGroupAddon>
    </I.InputGroup>,
  )

const inputGroupButtons = () =>
  column(
    <>
      <I.InputGroup data-part="group">
        <I.InputGroupInput data-part="rest" placeholder="Words" />
        <I.InputGroupAddon align="inline-end" data-part="end">
          <I.InputGroupButton data-part="button">
            <FileIcon />
            <Say part="button-text" />
          </I.InputGroupButton>
          <I.InputGroupButton size="icon-xs" data-part="square">
            <CopyIcon />
          </I.InputGroupButton>
        </I.InputGroupAddon>
        <I.InputGroupAddon data-part="start">
          <Kbd data-part="key">
            <Say part="key-text" />
          </Kbd>
        </I.InputGroupAddon>
      </I.InputGroup>
      <I.InputGroupButton size="sm" data-part="small">
        <FileIcon />
        <Say part="small-text" />
      </I.InputGroupButton>
      <I.InputGroupButton size="icon-sm" data-part="small-square">
        <CopyIcon />
      </I.InputGroupButton>
    </>,
  )

const inputGroupBlocks = (Control: typeof I.InputGroupInput | typeof I.InputGroupTextarea) =>
  column(
    <I.InputGroup data-part="group">
      <Control data-part="rest" placeholder="Words" />
      <I.InputGroupAddon align="block-start" data-part="start">
        <Say part="start-text" />
      </I.InputGroupAddon>
      <I.InputGroupAddon align="block-end" data-part="end">
        <Say part="end-text" />
      </I.InputGroupAddon>
    </I.InputGroup>,
  )

const field = (orientation: "vertical" | "horizontal" | "responsive", props: object) =>
  column(
    <F.Field orientation={orientation} data-part="field" {...props}>
      <F.FieldLabel data-part="label">
        <Say part="label-text" />
      </F.FieldLabel>
      <div data-part="control" style={{ height: 28, width: orientation === "vertical" ? undefined : 100 }} />
    </F.Field>,
  )

const fieldWhole = (invalid: boolean) =>
  column(
    <F.Field data-part="field" data-invalid={invalid}>
      <F.FieldLabel>
        <Say part="label-text" />
      </F.FieldLabel>
      <div data-part="control" style={{ height: 28 }} />
      <F.FieldDescription data-part="description">
        <Say part="description-text" />
      </F.FieldDescription>
      <F.FieldError data-part="error">
        <Say part="error-text" />
      </F.FieldError>
    </F.Field>,
  )

/** A label that is a card with a field in it, to pick one of a few. */
const choice = (on: boolean) =>
  column(
    <F.FieldLabel data-part="rest">
      <F.Field orientation="horizontal" data-part="field">
        <F.FieldContent data-part="content">
          <F.FieldTitle data-part="title">
            <Say part="title-text" />
          </F.FieldTitle>
          <F.FieldDescription data-part="description">
            <Say part="description-text" />
          </F.FieldDescription>
        </F.FieldContent>
        <Checkbox data-part="box" checked={on} />
      </F.Field>
    </F.FieldLabel>,
  )

/** The button of a select that is closed. */
const picker = (size: "sm" | "default", props: object, value: string | null = "one") => (
  <S.Select value={value} disabled={"disabled" in props}>
    <S.SelectTrigger size={size} data-part={size === "sm" ? "small" : "rest"} {...props}>
      <S.SelectValue>
        <Say part={size === "sm" ? "small-text" : "rest-text"} />
      </S.SelectValue>
    </S.SelectTrigger>
  </S.Select>
)
const pickers = (props: object, value?: string | null) =>
  column(
    <>
      {picker("default", props, value)}
      {picker("sm", props, value)}
    </>,
  )

const pickList = (aligned: boolean) => (
  <S.Select open value="two" modal={false}>
    <S.SelectTrigger data-part="trigger" style={{ ...at, top: 140 }}>
      <S.SelectValue>
        <Say part="trigger-text" />
      </S.SelectValue>
    </S.SelectTrigger>
    <S.SelectContent data-part="content" data-root="" alignItemWithTrigger={aligned}>
      <S.SelectGroup data-part="group">
        <S.SelectLabel data-part="label">
          <Say part="label-text" />
        </S.SelectLabel>
        <S.SelectItem value="one" data-part="item">
          <Say part="item-text" />
        </S.SelectItem>
        <S.SelectItem value="two" data-part="picked">
          <CopyIcon data-part="picked-icon" />
          <Say part="picked-text" />
        </S.SelectItem>
      </S.SelectGroup>
      <S.SelectSeparator data-part="separator" />
      <S.SelectGroup data-part="second-group">
        <S.SelectItem value="three" disabled data-part="disabled">
          <Say part="disabled-text" />
        </S.SelectItem>
      </S.SelectGroup>
    </S.SelectContent>
  </S.Select>
)

const fields: Record<string, Case> = {
  input: { draw: () => input({}) },
  "input/disabled": { draw: () => input({ disabled: true }) },
  "input/invalid": { draw: () => input({ "aria-invalid": true }) },
  "input/focus": { act: { focus: "rest" }, draw: () => input({}) },
  "input/invalid-focus": { act: { focus: "rest" }, draw: () => input({ "aria-invalid": true }) },
  textarea: { draw: () => textarea({}) },
  "textarea/disabled": { draw: () => textarea({ disabled: true }) },
  "textarea/invalid": { draw: () => textarea({ "aria-invalid": true }) },
  "textarea/focus": { act: { focus: "rest" }, draw: () => textarea({}) },
  "input-group": { draw: () => inputGroup({}) },
  "input-group/disabled": { draw: () => inputGroup({ disabled: true }) },
  "input-group/invalid": { draw: () => inputGroup({ "aria-invalid": true }) },
  "input-group/focus": { act: { focus: "rest" }, draw: () => inputGroup({}) },
  "input-group/invalid-focus": { act: { focus: "rest" }, draw: () => inputGroup({ "aria-invalid": true }) },
  "input-group/buttons": { draw: () => inputGroupButtons() },
  "input-group/blocks": { draw: () => inputGroupBlocks(I.InputGroupInput) },
  "input-group/textarea": { draw: () => inputGroupBlocks(I.InputGroupTextarea) },
  label: {
    draw: () =>
      column(
        <Label data-part="label">
          <Say part="label-text" />
        </Label>,
      ),
  },
  "label/disabled": {
    draw: () =>
      column(
        <div className="group" data-disabled="true">
          <Label data-part="label">
            <Say part="label-text" />
          </Label>
        </div>,
      ),
  },
  field: { draw: () => field("vertical", {}) },
  "field/horizontal": { draw: () => field("horizontal", {}) },
  "field/responsive": { draw: () => field("responsive", {}) },
  "field/responsive-wide": {
    draw: () =>
      column(
        <F.FieldGroup data-part="group" style={{ width: 396 }}>
          <F.Field orientation="responsive" data-part="field">
            <F.FieldLabel data-part="label">
              <Say part="label-text" />
            </F.FieldLabel>
            <div data-part="control" style={{ height: 28, width: 100 }} />
          </F.Field>
        </F.FieldGroup>,
      ),
  },
  "field/disabled": { draw: () => field("vertical", { "data-disabled": true }) },
  "field/whole": { draw: () => fieldWhole(false) },
  "field/invalid": { draw: () => fieldWhole(true) },
  "field/choice": { draw: () => choice(false) },
  "field/choice-on": { draw: () => choice(true) },
  "field/choice-hover": { act: { hover: "rest" }, draw: () => choice(false) },
  "field/choice-focus": { act: { focus: "box" }, draw: () => choice(false) },
  "field/set": {
    draw: () =>
      column(
        <F.FieldSet data-part="set" style={{ width: "100%" }}>
          <F.FieldLegend data-part="legend">
            <Say part="legend-text" />
          </F.FieldLegend>
          <F.FieldDescription data-part="description">
            <Say part="description-text" />
          </F.FieldDescription>
          <F.FieldGroup data-part="group">
            <F.Field data-part="first">
              <div data-part="control" style={{ height: 28 }} />
            </F.Field>
            <F.FieldSeparator data-part="separator">
              <Say part="separator-text" />
            </F.FieldSeparator>
            <F.FieldGroup data-part="inner">
              <F.Field data-part="second">
                <div data-part="second-control" style={{ height: 28 }} />
              </F.Field>
              <F.Field data-part="third">
                <div data-part="third-control" style={{ height: 28 }} />
              </F.Field>
            </F.FieldGroup>
          </F.FieldGroup>
        </F.FieldSet>,
      ),
  },
  "field/set-label": {
    draw: () =>
      column(
        <F.FieldSet data-part="set" style={{ width: "100%" }}>
          <F.FieldLegend variant="label" data-part="legend">
            <Say part="legend-text" />
          </F.FieldLegend>
          <RadioGroup data-part="group" value="on">
            <RadioGroupItem data-part="on" value="on" />
          </RadioGroup>
          <div data-part="control" style={{ height: 28 }} />
        </F.FieldSet>,
      ),
  },
  select: { draw: () => pickers({}) },
  "select/placeholder": { draw: () => pickers({}, null) },
  "select/disabled": { draw: () => pickers({ disabled: true }) },
  "select/invalid": { draw: () => pickers({ "aria-invalid": true }) },
  "select/hover": { act: { hover: "rest" }, draw: () => column(picker("default", {})) },
  "select/focus": { act: { focus: "rest" }, draw: () => column(picker("default", {})) },
  "select/open": { draw: () => pickList(true) },
  "select/open-beside": { draw: () => pickList(false) },
}

const messages = (align: "start" | "end", variant: "muted" | "ghost") =>
  column(
    <Ms.MessageGroup data-part="group" style={{ width: "100%" }}>
      <Ms.Message align={align} data-part="message">
        <Ms.MessageAvatar data-part="avatar">
          <Say part="avatar-text" />
        </Ms.MessageAvatar>
        <Ms.MessageContent data-part="content">
          <Ms.MessageHeader data-part="header">
            <Say part="header-text" />
          </Ms.MessageHeader>
          <B.Bubble variant={variant} data-part="bubble">
            <B.BubbleContent data-part="words">
              <Say part="words-text" />
            </B.BubbleContent>
          </B.Bubble>
          <Ms.MessageFooter data-part="footer">
            <Say part="footer-text" />
          </Ms.MessageFooter>
        </Ms.MessageContent>
      </Ms.Message>
      <Ms.Message align={align} data-part="second">
        <Ms.MessageAvatar data-part="second-avatar" />
        <Ms.MessageContent data-part="second-content">
          <B.Bubble variant={variant} data-part="second-bubble">
            <B.BubbleContent data-part="second-words">
              <Say part="second-text" />
            </B.BubbleContent>
          </B.Bubble>
        </Ms.MessageContent>
      </Ms.Message>
    </Ms.MessageGroup>,
  )

const BUBBLES = ["default", "secondary", "muted", "tinted", "outline", "ghost", "destructive"] as const

/** A bubble that is a button, to be hovered or focused. */
const pressed = (variant: (typeof BUBBLES)[number]) =>
  column(
    <B.Bubble variant={variant} data-part="bubble">
      <B.BubbleContent render={<button />} data-part="rest">
        <Say part="rest-text" />
      </B.BubbleContent>
    </B.Bubble>,
  )

const reactions = (side: "top" | "bottom", align: "start" | "end") =>
  column(
    <B.Bubble variant="muted" data-part="bubble">
      <B.BubbleContent data-part="words">
        <div style={{ width: 160 }}>
          <Say part="words-text" />
        </div>
      </B.BubbleContent>
      <B.BubbleReactions side={side} align={align} data-part="reactions">
        <Say part="reactions-text" />
      </B.BubbleReactions>
    </B.Bubble>,
  )

type Attached = Parameters<typeof At.Attachment>[0]
/** A file with everything it can have. */
const attached = (props: Attached, picture = false) => (
  <At.Attachment data-part="file" {...props}>
    <At.AttachmentMedia data-part="media" variant={picture ? "image" : "icon"}>
      <FileIcon />
    </At.AttachmentMedia>
    <At.AttachmentContent data-part="content">
      <At.AttachmentTitle data-part="title">
        <Say part="title-text" />
      </At.AttachmentTitle>
      <At.AttachmentDescription data-part="description">
        <Say part="description-text" />
      </At.AttachmentDescription>
    </At.AttachmentContent>
    <At.AttachmentActions data-part="actions">
      <At.AttachmentAction data-part="action">
        <CopyIcon />
      </At.AttachmentAction>
    </At.AttachmentActions>
  </At.Attachment>
)
/** One that opens. */
const opening = () =>
  column(
    <At.Attachment data-part="rest" size="sm">
      <At.AttachmentContent data-part="content">
        <At.AttachmentTitle data-part="title">
          <Say part="title-text" />
        </At.AttachmentTitle>
      </At.AttachmentContent>
      <At.AttachmentTrigger data-part="trigger" />
    </At.Attachment>,
  )

const marker = (variant: "default" | "separator" | "border") =>
  column(
    <Mk.Marker variant={variant} data-part="marker">
      <Mk.MarkerIcon data-part="icon">
        <FileIcon />
      </Mk.MarkerIcon>
      <Mk.MarkerContent data-part="content">
        <Say part="content-text" />
      </Mk.MarkerContent>
    </Mk.Marker>,
  )

const step = (name: string, status?: "running" | "error" | "pending") => (
  <Tr.TraceLine data-part={name} status={status}>
    <Tr.TraceIcon data-part={`${name}-icon`}>
      <FileIcon />
    </Tr.TraceIcon>
    <Tr.TraceTitle data-part={`${name}-title`}>
      <Say part={`${name}-text`} />
    </Tr.TraceTitle>
    <Tr.TraceDescription data-part={`${name}-description`}>
      <Say part={`${name}-detail`} />
    </Tr.TraceDescription>
  </Tr.TraceLine>
)
/** A step that opens something, to be hovered or focused. */
const stepButton = (status?: "error") =>
  column(
    <Tr.Trace data-part="trace">
      <button data-part="rest">{step("line", status)}</button>
    </Tr.Trace>,
  )
const steps = (open: boolean, status?: "error") =>
  column(
    <Tr.TraceCollapsible defaultOpen={open} data-part="steps">
      <Tr.TraceCollapsibleTrigger data-part="rest">{step("line", status)}</Tr.TraceCollapsibleTrigger>
      <Tr.TraceCollapsibleContent>
        <Tr.Trace data-part="trace">{step("inner")}</Tr.Trace>
      </Tr.TraceCollapsibleContent>
    </Tr.TraceCollapsible>,
  )

const codeLines = (
  <>
    <Cb.CodeBlockLine data-part="one">
      <Say part="one-text" />
    </Cb.CodeBlockLine>
    <Cb.CodeBlockLine data-part="two">
      <Say part="two-text" />
    </Cb.CodeBlockLine>
  </>
)
const code = (props: Parameters<typeof Cb.CodeBlock>[0], footer: boolean) =>
  column(
    <Cb.CodeBlock data-part="rest" {...props}>
      <Cb.CodeBlockHeader data-part="header">
        <Cb.CodeBlockTitle data-part="title">
          <Say part="title-text" />
        </Cb.CodeBlockTitle>
        <Cb.CodeBlockActions data-part="actions">
          <Cb.CodeBlockCopyButton data-part="copy" value="Words" />
        </Cb.CodeBlockActions>
      </Cb.CodeBlockHeader>
      <Cb.CodeBlockContent data-part="content">{codeLines}</Cb.CodeBlockContent>
      {footer && (
        <Cb.CodeBlockFooter data-part="footer">
          <Say part="footer-text" />
        </Cb.CodeBlockFooter>
      )}
    </Cb.CodeBlock>,
  )
/** Without a header: its button comes with the pointer. */
const codeBare = (size: "default" | "sm", shown = true) =>
  column(
    <Cb.CodeBlock data-part="rest" size={size}>
      <Cb.CodeBlockContent data-part="content">{codeLines}</Cb.CodeBlockContent>
      <Cb.CodeBlockActions data-part="actions">
        <Cb.CodeBlockCopyButton data-part={shown ? "copy" : undefined} value="Words" />
      </Cb.CodeBlockActions>
    </Cb.CodeBlock>,
  )
const codeNumbered = () =>
  column(
    <Cb.CodeBlock data-part="code">
      <Cb.CodeBlockContent data-part="content" lineNumbers>
        {(["default", "added", "removed", "highlighted"] as const).map((variant) => (
          <Cb.CodeBlockLine key={variant} variant={variant} data-part={variant}>
            <Say part={`${variant}-text`} />
          </Cb.CodeBlockLine>
        ))}
      </Cb.CodeBlockContent>
    </Cb.CodeBlock>,
  )

/** The second question of three, or the last one. */
const question = (last: boolean, multiple: boolean, props: object = {}) => {
  const choices = [{ value: "on" }, { value: "rest" }, { value: "off", disabled: true }]
  const items = ["first", "second", "third"].map((name) => ({ name, choices }))
  return column(
    <Q.Questionnaire data-part="questionnaire" items={items} item={last ? "third" : "second"} shortcuts="numbers">
      <Q.QuestionnaireProgress data-part="progress">
        <Say part="progress-text" />
      </Q.QuestionnaireProgress>
      <Q.QuestionnaireItem name={last ? "third" : "second"} multiple={multiple} data-part="item" {...props}>
        <Q.QuestionnaireTitle data-part="title">
          <Say part="title-text" />
        </Q.QuestionnaireTitle>
        {last && (
          <Q.QuestionnaireDescription data-part="description">
            <Say part="description-text" />
          </Q.QuestionnaireDescription>
        )}
        <Q.QuestionnaireChoices data-part="choices">
          <Q.QuestionnaireChoice value="on" defaultChecked data-part="on">
            <Say part="on-text" />
            <Q.QuestionnaireChoiceDescription>
              <Say part="on-detail" />
            </Q.QuestionnaireChoiceDescription>
          </Q.QuestionnaireChoice>
          <Q.QuestionnaireChoice value="rest" data-part="rest">
            <Say part="rest-text" />
          </Q.QuestionnaireChoice>
          <Q.QuestionnaireChoice value="off" disabled data-part="off">
            <Say part="off-text" />
          </Q.QuestionnaireChoice>
        </Q.QuestionnaireChoices>
        <Q.QuestionnaireError data-part="error">
          <Say part="error-text" />
        </Q.QuestionnaireError>
      </Q.QuestionnaireItem>
      <Q.QuestionnaireActions data-part="buttons">
        <Q.QuestionnairePrevious data-part="previous">
          <Say part="previous-text" />
        </Q.QuestionnairePrevious>
        <Q.QuestionnaireSkip data-part="skip">
          <Say part="skip-text" />
        </Q.QuestionnaireSkip>
        <Q.QuestionnaireNext data-part="next">
          <Say part="next-text" />
        </Q.QuestionnaireNext>
        <Q.QuestionnaireSubmit data-part="submit">
          <Say part="submit-text" />
        </Q.QuestionnaireSubmit>
      </Q.QuestionnaireActions>
    </Q.Questionnaire>,
  )
}
/** One question that is answered with words. */
const written = (props: object) =>
  column(
    <Q.Questionnaire data-part="questionnaire">
      <Q.QuestionnaireItem name="only" data-part="item">
        <Q.QuestionnaireInput data-part="rest" placeholder="Words" {...props} />
      </Q.QuestionnaireItem>
    </Q.Questionnaire>,
  )

const scroller = () => (
  <div data-part="root" data-root="" style={{ ...at, width: 300, height: 200 }}>
    <Sc.MessageScrollerProvider defaultScrollPosition="start">
      <Sc.MessageScroller data-part="scroller">
        <Sc.MessageScrollerViewport>
          <Sc.MessageScrollerContent>
            <Sc.MessageScrollerItem messageId="one" data-part="one" style={{ height: 40, width: 100 }} />
            <Sc.MessageScrollerItem messageId="two" data-part="two" style={{ height: 40, width: 100 }} />
            <Sc.MessageScrollerItem messageId="three" style={{ height: 400 }} />
          </Sc.MessageScrollerContent>
        </Sc.MessageScrollerViewport>
        <Sc.MessageScrollerButton data-part="button" />
      </Sc.MessageScroller>
    </Sc.MessageScrollerProvider>
  </div>
)

const chat: Record<string, Case> = {
  message: { draw: () => messages("start", "muted") },
  "message/end": { draw: () => messages("end", "muted") },
  "message/ghost": { draw: () => messages("start", "ghost") },
  bubble: {
    draw: () =>
      column(
        <B.BubbleGroup data-part="group" style={{ width: "100%" }}>
          {BUBBLES.map((variant) => (
            <B.Bubble key={variant} variant={variant} data-part={variant}>
              <B.BubbleContent data-part={`${variant}-words`}>
                <Say part={`${variant}-text`} />
              </B.BubbleContent>
            </B.Bubble>
          ))}
        </B.BubbleGroup>,
      ),
  },
  "bubble/wide": {
    draw: () =>
      column(
        <B.BubbleGroup data-part="group" style={{ width: "100%" }}>
          {(["muted", "ghost"] as const).map((variant) => (
            <B.Bubble key={variant} variant={variant} align="end" data-part={variant}>
              <B.BubbleContent data-part={`${variant}-words`}>
                <div style={{ width: 600 }}>
                  <Say part={`${variant}-text`} />
                </div>
              </B.BubbleContent>
            </B.Bubble>
          ))}
        </B.BubbleGroup>,
      ),
  },
  ...Object.fromEntries(
    BUBBLES.map((variant) => [`bubble/${variant}-hover`, { act: { hover: "rest" }, draw: () => pressed(variant) }]),
  ),
  "bubble/focus": { act: { focus: "rest" }, draw: () => pressed("muted") },
  "bubble/reactions": { draw: () => reactions("bottom", "end") },
  "bubble/reactions-top": { draw: () => reactions("top", "start") },
  attachment: { draw: () => column(attached({})) },
  "attachment/sm": { draw: () => column(attached({ size: "sm" })) },
  "attachment/xs": { draw: () => column(attached({ size: "xs" })) },
  "attachment/idle": { draw: () => column(attached({ state: "idle" })) },
  "attachment/uploading": { draw: () => column(attached({ state: "uploading" })) },
  "attachment/processing": { draw: () => column(attached({ state: "processing" })) },
  "attachment/error": { draw: () => column(attached({ state: "error" })) },
  "attachment/image": { draw: () => column(attached({ size: "sm" }, true)) },
  "attachment/image-uploading": { draw: () => column(attached({ size: "sm", state: "uploading" }, true)) },
  "attachment/vertical": { draw: () => column(attached({ orientation: "vertical" })) },
  "attachment/vertical-xs": { draw: () => column(attached({ orientation: "vertical", size: "xs" })) },
  "attachment/bare": {
    draw: () =>
      column(
        <At.Attachment data-part="file" orientation="vertical" size="sm">
          <At.AttachmentMedia data-part="media">
            <FileIcon />
          </At.AttachmentMedia>
        </At.Attachment>,
      ),
  },
  "attachment/hover": { act: { hover: "trigger" }, draw: () => opening() },
  "attachment/focus": { act: { focus: "trigger" }, draw: () => opening() },
  "attachment/group": {
    draw: () =>
      column(
        <At.AttachmentGroup data-part="group" style={{ width: "100%" }}>
          {["one", "two", "three"].map((name) => (
            <At.Attachment key={name} size="sm" data-part={name}>
              <At.AttachmentContent>
                <At.AttachmentTitle>
                  <Say part={`${name}-text`} />
                </At.AttachmentTitle>
              </At.AttachmentContent>
            </At.Attachment>
          ))}
        </At.AttachmentGroup>,
      ),
  },
  marker: { draw: () => marker("default") },
  "marker/separator": { draw: () => marker("separator") },
  "marker/border": { draw: () => marker("border") },
  collapsible: {
    draw: () =>
      column(
        <Co.Collapsible defaultOpen data-part="collapsible">
          <Co.CollapsibleTrigger data-part="trigger">
            <Say part="trigger-text" />
          </Co.CollapsibleTrigger>
          <Co.CollapsibleContent data-part="content">
            <Say part="content-text" />
          </Co.CollapsibleContent>
        </Co.Collapsible>,
      ),
  },
  trace: {
    draw: () =>
      column(
        <Tr.Trace data-part="trace">
          {step("line")}
          {step("running", "running")}
          {step("error", "error")}
          {step("pending", "pending")}
        </Tr.Trace>,
      ),
  },
  "trace/hover": { act: { hover: "rest" }, draw: () => stepButton() },
  "trace/error-hover": { act: { hover: "rest" }, draw: () => stepButton("error") },
  "trace/focus": { act: { focus: "rest" }, draw: () => stepButton() },
  "trace/open": { draw: () => steps(true) },
  "trace/closed": { draw: () => steps(false) },
  "trace/closed-error": { draw: () => steps(false, "error") },
  "trace/closed-hover": { act: { hover: "rest" }, draw: () => steps(false) },
  "code-block": { draw: () => code({}, true) },
  "code-block/sm": { draw: () => code({ size: "sm" }, true) },
  "code-block/plain": { draw: () => code({}, false) },
  "code-block/destructive": { draw: () => code({ variant: "destructive" }, false) },
  "code-block/bare": { draw: () => codeBare("default", false) },
  "code-block/bare-hover": { act: { hover: "rest" }, draw: () => codeBare("default") },
  "code-block/sm-hover": { act: { hover: "rest" }, draw: () => codeBare("sm") },
  "code-block/focus": { act: { focus: "content" }, draw: () => codeBare("default") },
  "code-block/numbered": { draw: () => codeNumbered() },
  questionnaire: { draw: () => question(false, false) },
  "questionnaire/hover": { act: { hover: "rest" }, draw: () => question(false, false) },
  "questionnaire/multiple": { draw: () => question(true, true) },
  "questionnaire/invalid": { draw: () => question(true, false, { invalid: true }) },
  "questionnaire/input": { draw: () => written({}) },
  "questionnaire/input-disabled": { draw: () => written({ disabled: true }) },
  "questionnaire/input-focus": { act: { focus: "rest" }, draw: () => written({}) },
  "message-scroller": { draw: () => scroller() },
}

/** Two rows under a head, with a sum and a caption. Every column has its width, as its words are boxes. */
const table = () =>
  column(
    <Ta.Table data-part="table">
      <Ta.TableCaption data-part="caption">
        <Say part="caption-text" />
      </Ta.TableCaption>
      <Ta.TableHeader data-part="header">
        <Ta.TableRow data-part="head-row">
          <Ta.TableHead data-part="head" style={{ width: 100 }}>
            <Say part="head-text" />
          </Ta.TableHead>
          <Ta.TableHead style={{ width: 200 }} />
        </Ta.TableRow>
      </Ta.TableHeader>
      <Ta.TableBody data-part="body">
        <Ta.TableRow data-part="rest">
          <Ta.TableCell data-part="cell">
            <Say part="cell-text" />
          </Ta.TableCell>
          <Ta.TableCell data-part="second-cell">
            <Say part="second-text" />
          </Ta.TableCell>
        </Ta.TableRow>
        <Ta.TableRow data-part="selected" data-state="selected">
          <Ta.TableCell>
            <Say part="selected-text" />
          </Ta.TableCell>
          <Ta.TableCell />
        </Ta.TableRow>
        <Ta.TableRow data-part="last">
          <Ta.TableCell>
            <Say part="last-text" />
          </Ta.TableCell>
          <Ta.TableCell />
        </Ta.TableRow>
      </Ta.TableBody>
      <Ta.TableFooter data-part="footer">
        <Ta.TableRow data-part="sum">
          <Ta.TableCell>
            <Say part="sum-text" />
          </Ta.TableCell>
          <Ta.TableCell />
        </Ta.TableRow>
      </Ta.TableFooter>
    </Ta.Table>,
  )

const breadcrumb = () =>
  column(
    <Br.Breadcrumb data-part="breadcrumb">
      <Br.BreadcrumbList data-part="list">
        <Br.BreadcrumbItem data-part="item">
          <Br.BreadcrumbLink data-part="rest" href="#">
            <Say part="rest-text" />
          </Br.BreadcrumbLink>
        </Br.BreadcrumbItem>
        <Br.BreadcrumbSeparator />
        <Br.BreadcrumbItem>
          <Br.BreadcrumbEllipsis data-part="ellipsis" />
        </Br.BreadcrumbItem>
        <Br.BreadcrumbSeparator data-part="separator" />
        <Br.BreadcrumbItem>
          <Br.BreadcrumbPage data-part="page">
            <Say part="page-text" />
          </Br.BreadcrumbPage>
        </Br.BreadcrumbItem>
      </Br.BreadcrumbList>
    </Br.Breadcrumb>,
  )

/** What does not fit in its place, downwards or both ways. */
const scrolls = (both: boolean) =>
  column(
    <Sa.ScrollArea data-part="area" style={{ width: 200, height: 100, borderRadius: 7 }}>
      <div data-part="inside" style={{ width: both ? 400 : 100, height: 400 }} />
      {both && <Sa.ScrollBar data-part="across" orientation="horizontal" />}
    </Sa.ScrollArea>,
  )

const places: Record<string, Case> = {
  table: { draw: table },
  "table/hover": { act: { hover: "rest" }, draw: table },
  breadcrumb: { draw: breadcrumb },
  "breadcrumb/hover": { act: { hover: "rest" }, draw: breadcrumb },
  "scroll-area": { draw: () => scrolls(false) },
  "scroll-area/both": { draw: () => scrolls(true) },
  "scroll-area/focus": { act: { focus: "area" }, draw: () => scrolls(false) },
}

/** Two parts of an accordion: one open, one closed. */
const accordion = (off = false) =>
  column(
    <Ac.Accordion data-part="accordion" defaultValue={["a"]}>
      <Ac.AccordionItem value="a" data-part="first">
        <Ac.AccordionTrigger data-part="open" aria-disabled={off || undefined}>
          <Say part="open-text" />
        </Ac.AccordionTrigger>
        <Ac.AccordionContent>
          <Say part="content-text" />
        </Ac.AccordionContent>
      </Ac.AccordionItem>
      <Ac.AccordionItem value="b" data-part="second">
        <Ac.AccordionTrigger data-part="closed" aria-disabled={off || undefined}>
          <Say part="closed-text" />
        </Ac.AccordionTrigger>
        <Ac.AccordionContent>
          <Say part="hidden-text" />
        </Ac.AccordionContent>
      </Ac.AccordionItem>
    </Ac.Accordion>,
  )

/** A code of four, in two groups. */
const otp = (props: object = {}, slot: object = {}) =>
  column(
    <O.InputOTP maxLength={4} {...props}>
      <O.InputOTPGroup data-part="group">
        <O.InputOTPSlot index={0} data-part="first" {...slot} />
        <O.InputOTPSlot index={1} data-part="second" {...slot} />
      </O.InputOTPGroup>
      <O.InputOTPSeparator data-part="separator" />
      <O.InputOTPGroup data-part="group-two">
        <O.InputOTPSlot index={2} data-part="third" {...slot} />
        <O.InputOTPSlot index={3} data-part="fourth" {...slot} />
      </O.InputOTPGroup>
    </O.InputOTP>,
  )

const itemSizes = ["default", "sm", "xs"] as const
type ItemSize = (typeof itemSizes)[number]

/** An item with everything that stands in a row. */
const item = (size: ItemSize, media: "icon" | "image" = "icon") =>
  column(
    <It.Item size={size} variant="outline" data-part="item">
      <It.ItemMedia variant={media} data-part="media">
        {media === "icon" ? <FileIcon /> : <img src={picture} />}
      </It.ItemMedia>
      <It.ItemContent data-part="content">
        <It.ItemTitle data-part="title">
          <Say part="title-text" />
        </It.ItemTitle>
        <It.ItemDescription data-part="description">
          <Say part="description-text" />
        </It.ItemDescription>
      </It.ItemContent>
      <It.ItemContent data-part="beside">
        <Say part="beside-text" />
      </It.ItemContent>
      <It.ItemActions data-part="actions">
        <Button data-part="button">
          <Say part="button-text" />
        </Button>
        <Say part="action-text" />
      </It.ItemActions>
    </It.Item>,
  )

const itemGroup = (size: ItemSize) =>
  column(
    <It.ItemGroup data-part="group">
      <It.Item size={size} data-part="first">
        <It.ItemMedia data-part="media">
          <Say part="media-text" />
        </It.ItemMedia>
        <It.ItemContent>
          <It.ItemTitle>
            <Say part="first-text" />
          </It.ItemTitle>
        </It.ItemContent>
      </It.Item>
      <It.ItemSeparator data-part="separator" />
      <It.Item size={size} variant="muted" data-part="second">
        <It.ItemHeader data-part="header">
          <Say part="header-text" />
          <Say part="header-end-text" />
        </It.ItemHeader>
        <It.ItemContent>
          <Say part="second-text" />
        </It.ItemContent>
        <It.ItemFooter data-part="footer">
          <Say part="footer-text" />
          <Say part="footer-end-text" />
        </It.ItemFooter>
      </It.Item>
    </It.ItemGroup>,
  )

const itemLink = () =>
  column(
    <It.Item data-part="rest" render={<a href="#" />}>
      <It.ItemContent>
        <It.ItemTitle>
          <Say part="rest-text" />
        </It.ItemTitle>
      </It.ItemContent>
    </It.Item>,
  )

/** The system's own list opens from it, so its width is given: no width depends on the letters. */
const nativeSelect = (props: object = {}) =>
  column(
    <N.NativeSelect className="w-[120px]" data-part="rest" {...props}>
      <N.NativeSelectOption value="one">Words</N.NativeSelectOption>
      <N.NativeSelectOptGroup label="Group">
        <N.NativeSelectOption value="two">Other</N.NativeSelectOption>
      </N.NativeSelectOptGroup>
    </N.NativeSelect>,
  )

const pageWords = (part: string) => (<Say part={part} />) as unknown as string
const pagination = () =>
  column(
    <Pg.Pagination data-part="pagination">
      <Pg.PaginationContent data-part="content">
        <Pg.PaginationItem>
          <Pg.PaginationPrevious href="#" data-part="previous" text={pageWords("previous-text")} />
        </Pg.PaginationItem>
        <Pg.PaginationItem>
          <Pg.PaginationLink href="#" data-part="link">
            <Say part="link-text" />
          </Pg.PaginationLink>
        </Pg.PaginationItem>
        <Pg.PaginationItem>
          <Pg.PaginationLink href="#" isActive data-part="active">
            <Say part="active-text" />
          </Pg.PaginationLink>
        </Pg.PaginationItem>
        <Pg.PaginationItem>
          <Pg.PaginationEllipsis data-part="ellipsis" />
        </Pg.PaginationItem>
        <Pg.PaginationItem>
          <Pg.PaginationNext href="#" data-part="next" text={pageWords("next-text")} />
        </Pg.PaginationItem>
      </Pg.PaginationContent>
    </Pg.Pagination>,
    400,
  )
const pageLink = (isActive: boolean) =>
  column(
    <Pg.PaginationContent>
      <Pg.PaginationItem>
        <Pg.PaginationLink href="#" isActive={isActive} data-part="rest">
          <Say part="rest-text" />
        </Pg.PaginationLink>
      </Pg.PaginationItem>
    </Pg.PaginationContent>,
  )

/** Two panels with a line between them, a quarter and three quarters of the room. */
const resizable = (orientation: "horizontal" | "vertical", withHandle: boolean) =>
  column(
    <div style={{ width: 281, height: 121 }}>
      <Rz.ResizablePanelGroup orientation={orientation} data-part="group">
        <Rz.ResizablePanel defaultSize="25%">
          <Say part="first-text" />
        </Rz.ResizablePanel>
        <Rz.ResizableHandle withHandle={withHandle} data-part="rest" />
        <Rz.ResizablePanel defaultSize="75%">
          <Say part="second-text" />
        </Rz.ResizablePanel>
      </Rz.ResizablePanelGroup>
    </div>,
  )

const slider = (props: object) => column(<Slider data-part="rest" {...props} />)
const uprightSlider = (props: object) =>
  column(
    <div style={{ height: 200, display: "flex" }}>
      <Slider orientation="vertical" data-part="rest" {...props} />
    </div>,
  )

const toggleGroup = (props: object, one = false) => (
  <div data-part="root" data-root="" style={{ ...at, width: 300, display: "flex", flexDirection: "column", alignItems: "flex-start" }}>
    <ToggleGroup data-part="group" defaultValue={one ? [] : ["a"]} {...props}>
      <ToggleGroupItem value="a" data-part={one ? "rest" : "first"}>
        <FileIcon data-icon="inline-start" />
        <Say part="first-text" />
      </ToggleGroupItem>
      <ToggleGroupItem value="b" data-part="middle">
        <Say part="middle-text" />
      </ToggleGroupItem>
      <ToggleGroupItem value="c" data-part="last">
        <Say part="last-text" />
        <CopyIcon data-icon="inline-end" />
      </ToggleGroupItem>
    </ToggleGroup>
  </div>
)

function toggleGroups(): Record<string, Case> {
  const all: Record<string, Case> = { "toggle-group": { draw: () => toggleGroup({}) } }
  for (const variant of ["default", "outline"]) {
    for (const size of ["sm", "default", "lg"]) {
      for (const orientation of ["horizontal", "vertical"]) {
        all[`toggle-group/${variant}-${size}-${orientation}`] = {
          draw: () => toggleGroup({ variant, size, orientation }),
        }
        all[`toggle-group/${variant}-${size}-${orientation}-joined`] = {
          draw: () => toggleGroup({ variant, size, orientation, spacing: 0 }),
        }
      }
    }
    const joined = () => toggleGroup({ variant, spacing: 0 }, true)
    all[`toggle-group/${variant}-hover`] = { act: { hover: "rest" }, draw: joined }
    all[`toggle-group/${variant}-focus`] = { act: { focus: "rest" }, draw: joined }
  }
  all["toggle-group/disabled"] = { draw: () => toggleGroup({ disabled: true }) }
  return all
}

/** The small parts that Glint itself has no place for yet. */
const small: Record<string, Case> = {
  accordion: { draw: () => accordion() },
  "accordion/focus": { act: { focus: "open" }, draw: () => accordion() },
  "accordion/disabled": { draw: () => accordion(true) },
  "aspect-ratio": {
    draw: () =>
      column(
        <AspectRatio ratio={16 / 9} data-part="box" className="w-[160px] bg-muted">
          <Say part="box-text" />
        </AspectRatio>,
      ),
  },
  "input-otp": { draw: () => otp({ defaultValue: "12" }) },
  "input-otp/focus": { act: { focus: "third" }, draw: () => otp({ defaultValue: "12" }) },
  "input-otp/full-focus": { act: { focus: "fourth" }, draw: () => otp({ defaultValue: "1234" }) },
  "input-otp/invalid": { draw: () => otp({ defaultValue: "12" }, { "aria-invalid": true }) },
  "input-otp/invalid-focus": {
    act: { focus: "third" },
    draw: () => otp({ defaultValue: "12" }, { "aria-invalid": true }),
  },
  "input-otp/disabled": { draw: () => otp({ defaultValue: "12", disabled: true }) },
  ...Object.fromEntries(
    itemSizes.flatMap((size) => [
      [size === "default" ? "item" : `item/${size}`, { draw: () => item(size) }],
      [`item/image-${size}`, { draw: () => item(size, "image") }],
      [`item/group-${size}`, { draw: () => itemGroup(size) }],
    ]),
  ),
  "item/link-hover": { act: { hover: "rest" }, draw: itemLink },
  "item/link-focus": { act: { focus: "rest" }, draw: itemLink },
  "native-select": { draw: () => nativeSelect() },
  "native-select/sm": { draw: () => nativeSelect({ size: "sm" }) },
  "native-select/hover": { act: { hover: "rest" }, draw: () => nativeSelect() },
  "native-select/focus": { act: { focus: "rest" }, draw: () => nativeSelect() },
  "native-select/invalid": { draw: () => nativeSelect({ "aria-invalid": true }) },
  "native-select/disabled": { draw: () => nativeSelect({ disabled: true }) },
  pagination: { draw: pagination },
  "pagination/hover": { act: { hover: "rest" }, draw: () => pageLink(false) },
  "pagination/focus": { act: { focus: "rest" }, draw: () => pageLink(false) },
  "pagination/active-hover": { act: { hover: "rest" }, draw: () => pageLink(true) },
  resizable: { draw: () => resizable("horizontal", false) },
  "resizable/handle": { draw: () => resizable("horizontal", true) },
  "resizable/vertical": { draw: () => resizable("vertical", false) },
  "resizable/vertical-handle": { draw: () => resizable("vertical", true) },
  "resizable/focus": { act: { focus: "rest" }, draw: () => resizable("horizontal", true) },
  skeleton: {
    draw: () =>
      column(
        <>
          <Skeleton data-part="line" style={{ width: 200, height: 14 }} />
          <Skeleton data-part="round" className="size-10 rounded-full" />
        </>,
      ),
  },
  slider: { draw: () => slider({ defaultValue: [40] }) },
  "slider/least": { draw: () => slider({ defaultValue: [0] }) },
  "slider/most": { draw: () => slider({ defaultValue: [100] }) },
  "slider/range": { draw: () => slider({ defaultValue: [20, 70] }) },
  "slider/hover": { act: { hover: "rest" }, draw: () => slider({ defaultValue: [50] }) },
  "slider/disabled": { draw: () => slider({ defaultValue: [40], disabled: true }) },
  "slider/vertical": { draw: () => uprightSlider({ defaultValue: [40] }) },
  "slider/vertical-range": { draw: () => uprightSlider({ defaultValue: [20, 70] }) },
  ...toggleGroups(),
}

/** What a component draws by itself gets its name once it stands. */
function Named({ parts, children }: { parts: [selector: string, name: string][]; children: ReactNode }) {
  useEffect(() => {
    const named = setInterval(() => {
      for (const [selector, name] of parts) {
        const part = document.querySelector<HTMLElement>(selector)
        if (!part) continue
        part.dataset.part = name
        if (name === "content") part.dataset.root = ""
      }
    }, 30)
    return () => clearInterval(named)
  }, [])
  return children
}

const sheet = (side: "top" | "right" | "bottom" | "left") => (
  <Named parts={[['[data-slot="sheet-close"]', "sheet-close"]]}>
    <Sh.Sheet open>
      <Sh.SheetContent side={side} data-part="content" data-root="" initialFocus={false}>
        <Sh.SheetHeader data-part="header">
          <Sh.SheetTitle>
            <Say part="title-text" />
          </Sh.SheetTitle>
          <Sh.SheetDescription>
            <Say part="description-text" />
          </Sh.SheetDescription>
        </Sh.SheetHeader>
        <Say part="body-text" />
        <Sh.SheetFooter data-part="footer">
          <Button data-part="ok">
            <Say part="ok-text" />
          </Button>
        </Sh.SheetFooter>
      </Sh.SheetContent>
    </Sh.Sheet>
  </Named>
)

const drawer = (swipeDirection: "up" | "right" | "down" | "left", showSwipeHandle = false) => (
  <Named parts={[['[data-slot="drawer-swipe-handle"]', "drawer-swipe-handle"]]}>
    <Dr.Drawer open swipeDirection={swipeDirection} showSwipeHandle={showSwipeHandle}>
      <Dr.DrawerContent data-part="content" data-root="" initialFocus={false}>
        <Dr.DrawerHeader data-part="header">
          <Dr.DrawerTitle>
            <Say part="title-text" />
          </Dr.DrawerTitle>
          <Dr.DrawerDescription>
            <Say part="description-text" />
          </Dr.DrawerDescription>
        </Dr.DrawerHeader>
        <Say part="body-text" />
        <Dr.DrawerFooter data-part="footer">
          <Button data-part="ok">
            <Say part="ok-text" />
          </Button>
        </Dr.DrawerFooter>
      </Dr.DrawerContent>
    </Dr.Drawer>
  </Named>
)

const barNames = (parts: ("rest" | "second" | "open" | "disabled")[]) => (
  <Mb.Menubar data-part="root" data-root="" style={at}>
    {parts.map((part) => (
      <Mb.MenubarMenu key={part} open={part === "open"} modal={false}>
        <Mb.MenubarTrigger data-part={part} disabled={part === "disabled"}>
          <Say part={`${part}-text`} />
        </Mb.MenubarTrigger>
      </Mb.MenubarMenu>
    ))}
  </Mb.Menubar>
)

/** The names in a row, 12 px apart, and the surface of the one that is open. */
const navigation = (children: ReactNode) => (
  <div data-part="root" data-root="" style={{ ...at, width: 300, height: 200 }}>
    <Nv.NavigationMenu>
      <Nv.NavigationMenuList style={{ gap: 12, justifyContent: "flex-start" }}>{children}</Nv.NavigationMenuList>
    </Nv.NavigationMenu>
  </div>
)
const navigationName = (part: string, props: object = {}) => (
  <Nv.NavigationMenuItem value={part}>
    <Nv.NavigationMenuTrigger data-part={part} {...props}>
      <Say part={`${part}-text`} />
    </Nv.NavigationMenuTrigger>
  </Nv.NavigationMenuItem>
)
const navigationLink = (part: string, props: object = {}) => (
  <Nv.NavigationMenuItem>
    <Nv.NavigationMenuLink href="#" data-part={part} {...props}>
      <Say part={`${part}-text`} />
    </Nv.NavigationMenuLink>
  </Nv.NavigationMenuItem>
)
const navigationSurface = () => (
  <Named parts={[[".bg-popover.shadow", "content"]]}>
    <Nv.NavigationMenu value="a" style={at}>
      <Nv.NavigationMenuList>
        <Nv.NavigationMenuItem value="a">
          <Nv.NavigationMenuTrigger data-part="trigger" />
          <Nv.NavigationMenuContent data-part="inside">
            <div style={{ width: 200 }}>
              <Nv.NavigationMenuLink data-part="link">
                <CopyIcon />
                <Say part="link-text" />
              </Nv.NavigationMenuLink>
              <Nv.NavigationMenuLink data-part="active" active>
                <Say part="active-text" />
              </Nv.NavigationMenuLink>
            </div>
          </Nv.NavigationMenuContent>
        </Nv.NavigationMenuItem>
      </Nv.NavigationMenuList>
    </Nv.NavigationMenu>
  </Named>
)

const comboboxField = (props: object, clear = false) => (
  <Named
    parts={[
      ['[data-slot="input-group"]', "rest"],
      ['[data-slot="input-group-control"]', "field"],
      ['[data-slot="input-group-button"]', "combobox-trigger"],
      ['[data-slot="combobox-clear"]', "input-group-clear"],
    ]}
  >
    {column(
      <Cx.Combobox defaultValue={clear ? "one" : null}>
        <Cx.ComboboxInput placeholder="Words" showClear={clear} className="w-full" {...props} />
      </Cx.Combobox>,
    )}
  </Named>
)

const comboboxOpen = () => (
  <Cx.Combobox open value="two" items={["one", "two", "three"]} modal={false}>
    <Cx.ComboboxTrigger data-part="trigger" style={{ ...at, height: 28 }} />
    <Cx.ComboboxContent data-part="content" data-root="" initialFocus={false}>
      <Cx.ComboboxList data-part="list">
        <Cx.ComboboxGroup data-part="group">
          <Cx.ComboboxLabel data-part="label">
            <Say part="label-text" />
          </Cx.ComboboxLabel>
          <Cx.ComboboxItem value="one" data-part="item">
            <Say part="item-text" />
          </Cx.ComboboxItem>
          <Cx.ComboboxItem value="two" data-part="picked">
            <CopyIcon data-part="picked-icon" />
            <Say part="picked-text" />
          </Cx.ComboboxItem>
        </Cx.ComboboxGroup>
        <Cx.ComboboxSeparator data-part="separator" />
        <Cx.ComboboxGroup data-part="second-group">
          <Cx.ComboboxItem value="three" disabled data-part="disabled">
            <Say part="disabled-text" />
          </Cx.ComboboxItem>
        </Cx.ComboboxGroup>
      </Cx.ComboboxList>
    </Cx.ComboboxContent>
  </Cx.Combobox>
)

const comboboxInside = () => (
  <Named
    parts={[
      ['[data-slot="input-group"]', "group"],
      ['[data-slot="input-group-control"]', "field"],
    ]}
  >
    <Cx.Combobox open items={[]} modal={false}>
      <Cx.ComboboxTrigger data-part="trigger" style={{ ...at, height: 28 }} />
      <Cx.ComboboxContent data-part="content" data-root="" initialFocus={false}>
        <Cx.ComboboxInput placeholder="Words" showTrigger={false} />
        <Cx.ComboboxEmpty data-part="empty">
          <Say part="empty-text" />
        </Cx.ComboboxEmpty>
        <Cx.ComboboxList data-part="list">{() => null}</Cx.ComboboxList>
      </Cx.ComboboxContent>
    </Cx.Combobox>
  </Named>
)

const comboboxChips = (chosen: string[], props: object = {}) => (
  <Named parts={[['[data-slot="combobox-chip"]:not([data-part="plain"]) [data-slot="combobox-chip-remove"]', "combobox-chip-remove"]]}>
    {column(
      <Cx.Combobox multiple defaultValue={chosen}>
        <Cx.ComboboxChips data-part="chips" style={{ width: "100%" }}>
          {chosen.map((one) => (
            <Cx.ComboboxChip key={one} data-part={one} showRemove={one !== "plain"}>
              {/* What it says is as wide as its letters, so here it says nothing. */}
              <span style={{ width: 0 }} />
            </Cx.ComboboxChip>
          ))}
          <Cx.ComboboxChipsInput data-part="typed" {...props} />
        </Cx.ComboboxChips>
      </Cx.Combobox>,
    )}
  </Named>
)

const comboboxButton = () =>
  column(
    <Cx.Combobox>
      <Cx.ComboboxTrigger render={<Button variant="outline" data-part="button" />}>
        <Say part="button-text" />
      </Cx.ComboboxTrigger>
    </Cx.Combobox>,
  )

type Kind = "default" | "success" | "info" | "warning" | "error" | "loading"
function Sonners({ kind, whole }: { kind: Kind; whole: boolean }) {
  useEffect(() => {
    const words = { description: whole ? "Words" : undefined, duration: Infinity, closeButton: whole }
    const buttons = whole
      ? { action: { label: <Say part="action-text" />, onClick() {} }, cancel: { label: <Say part="cancel-text" />, onClick() {} } }
      : {}
    const make = kind === "default" ? say : say[kind]
    make("Words", { ...words, ...buttons })
    const still = setInterval(() => {
      const wheel = document.querySelector<SVGElement>(".animate-spin")
      if (wheel) wheel.style.animation = "none"
    }, 30)
    return () => clearInterval(still)
  }, [])
  return (
    <Named
      parts={[
        ["[data-sonner-toast]", "content"],
        ["[data-content]", "sonner-content"],
        ["[data-title]", "sonner-title"],
        ["[data-description]", "sonner-description"],
        ["[data-sonner-toast] > [data-icon]", "sonner-icon"],
        ["[data-button][data-action]", "action"],
        ["[data-button][data-cancel]", "cancel"],
        ["[data-close-button]", "close"],
      ]}
    >
      <Sonner
        position="top-right"
        theme={document.documentElement.classList.contains("dark") ? "dark" : "light"}
        style={{ "--normal-bg": "var(--popover)", "--normal-text": "var(--popover-foreground)", "--normal-border": "var(--border)", "--border-radius": "var(--radius)" } as object}
      />
    </Named>
  )
}

/** A page with a sidebar: what the component draws around it has names of its own. */
const withSidebar = (sidebar: ReactNode, open = true, side: "left" | "right" = "left") => (
  <Named
    parts={[
      ['[data-slot="sidebar-container"]', "sidebar-container"],
      ['[data-slot="sidebar-inner"]', "sidebar-inner"],
    ]}
  >
    <Sb.SidebarProvider open={open} data-part="root" data-root="">
      {side === "left" && sidebar}
      <Sb.SidebarInset data-part="page">
        <Sb.SidebarTrigger data-part="toggle" />
      </Sb.SidebarInset>
      {side === "right" && sidebar}
    </Sb.SidebarProvider>
  </Named>
)
const sidebarParts = () => (
  <>
    <Sb.SidebarHeader data-part="header">
      <Sb.SidebarInput data-part="input" placeholder="Words" />
    </Sb.SidebarHeader>
    <Sb.SidebarSeparator data-part="separator" />
    <Sb.SidebarContent data-part="scrolls">
      <Sb.SidebarGroup data-part="group">
        <Sb.SidebarGroupLabel data-part="label">
          <Say part="label-text" />
        </Sb.SidebarGroupLabel>
        <Sb.SidebarGroupAction data-part="group-action">
          <SearchIcon />
        </Sb.SidebarGroupAction>
        <Sb.SidebarGroupContent data-part="group-content">
          <Sb.SidebarMenu data-part="menu">
            <Sb.SidebarMenuItem data-part="row">
              <Sb.SidebarMenuButton data-part="button">
                <FileIcon />
                <Say part="button-text" />
              </Sb.SidebarMenuButton>
              <Sb.SidebarMenuAction data-part="action">
                <CopyIcon />
              </Sb.SidebarMenuAction>
            </Sb.SidebarMenuItem>
            <Sb.SidebarMenuItem>
              <Sb.SidebarMenuButton data-part="active" isActive>
                <Say part="active-text" />
              </Sb.SidebarMenuButton>
              <Sb.SidebarMenuBadge data-part="badge">
                <Say part="badge-text" />
              </Sb.SidebarMenuBadge>
              <Sb.SidebarMenuSub data-part="sub">
                <Sb.SidebarMenuSubItem data-part="sub-row">
                  <Sb.SidebarMenuSubButton data-part="md">
                    <InfoIcon />
                    <Say part="md-text" />
                  </Sb.SidebarMenuSubButton>
                </Sb.SidebarMenuSubItem>
                <Sb.SidebarMenuSubItem>
                  <Sb.SidebarMenuSubButton data-part="sm" size="sm" isActive>
                    <Say part="sm-text" />
                  </Sb.SidebarMenuSubButton>
                </Sb.SidebarMenuSubItem>
              </Sb.SidebarMenuSub>
            </Sb.SidebarMenuItem>
          </Sb.SidebarMenu>
        </Sb.SidebarGroupContent>
      </Sb.SidebarGroup>
    </Sb.SidebarContent>
    <Sb.SidebarFooter data-part="footer">
      <Say part="footer-text" />
    </Sb.SidebarFooter>
  </>
)
type SidebarProps = Parameters<typeof Sb.Sidebar>[0]
const sidebar = (props: SidebarProps, open = true) =>
  withSidebar(<Sb.Sidebar {...props}>{sidebarParts()}</Sb.Sidebar>, open, props.side)

/** The rows alone, in a sidebar that never closes. */
const sidebarRows = (children: ReactNode) => (
  <Sb.SidebarProvider data-part="root" data-root="" style={{ ...at, width: 240, minHeight: 0 }}>
    <Sb.Sidebar collapsible="none" data-part="sidebar">
      <Sb.SidebarGroup data-part="group">
        <Sb.SidebarMenu data-part="menu">{children}</Sb.SidebarMenu>
      </Sb.SidebarGroup>
    </Sb.Sidebar>
  </Sb.SidebarProvider>
)
const sidebarRow = (part: string, props: Parameters<typeof Sb.SidebarMenuButton>[0] = {}, more?: ReactNode) => (
  <Sb.SidebarMenuItem>
    <Sb.SidebarMenuButton data-part={part} {...props}>
      <Say part={`${part}-text`} />
    </Sb.SidebarMenuButton>
    {more}
  </Sb.SidebarMenuItem>
)
/** How wide a line of a row on its way is, is chance's. */
const sidebarWaiting = () => (
  <Named
    parts={[
      ['[data-sidebar="menu-skeleton-icon"]', "sidebar-skeleton-icon"],
      ['[data-sidebar="menu-skeleton-text"]', "sidebar-skeleton-text"],
    ]}
  >
    <style>{`[data-sidebar="menu-skeleton-text"] { --skeleton-width: 70% !important }`}</style>
    {sidebarRows(<Sb.SidebarMenuSkeleton showIcon data-part="line" />)}
  </Named>
)

const panels: Record<string, Case> = {
  ...menus("menubar"),
  "menubar/names": { draw: () => barNames(["rest", "open", "disabled"]) },
  "menubar/names-hover": { act: { hover: "rest" }, draw: () => barNames(["rest"]) },
  sheet: { draw: () => sheet("right") },
  "sheet/left": { draw: () => sheet("left") },
  "sheet/top": { draw: () => sheet("top") },
  "sheet/bottom": { draw: () => sheet("bottom") },
  drawer: { draw: () => drawer("down") },
  "drawer/up": { draw: () => drawer("up") },
  "drawer/left": { draw: () => drawer("left") },
  "drawer/right": { draw: () => drawer("right") },
  "drawer/handle-down": { draw: () => drawer("down", true) },
  "drawer/handle-up": { draw: () => drawer("up", true) },
  "drawer/handle-left": { draw: () => drawer("left", true) },
  "drawer/handle-right": { draw: () => drawer("right", true) },
  "navigation-menu": {
    draw: () =>
      navigation(
        <>
          {navigationName("rest")}
          {navigationName("disabled", { disabled: true })}
          {navigationLink("link")}
        </>,
      ),
  },
  "navigation-menu/hover": { act: { hover: "rest" }, draw: () => navigation(navigationName("rest")) },
  "navigation-menu/focus": { act: { focus: "rest" }, draw: () => navigation(navigationName("rest")) },
  "navigation-menu/links": {
    draw: () =>
      navigation(
        <>
          {navigationLink("active", { active: true })}
          {navigationLink("as-name", { className: Nv.navigationMenuTriggerStyle() })}
        </>,
      ),
  },
  "navigation-menu/link-hover": { act: { hover: "rest" }, draw: () => navigation(navigationLink("rest")) },
  "navigation-menu/link-focus": { act: { focus: "rest" }, draw: () => navigation(navigationLink("rest")) },
  "navigation-menu/open": { draw: () => navigationSurface() },
  combobox: { draw: () => comboboxField({}) },
  "combobox/clear": { draw: () => comboboxField({}, true) },
  "combobox/disabled": { draw: () => comboboxField({ disabled: true }) },
  "combobox/invalid": { draw: () => comboboxField({ "aria-invalid": true }) },
  "combobox/focus": { act: { focus: "field" }, draw: () => comboboxField({}) },
  "combobox/open": { draw: () => comboboxOpen() },
  "combobox/open-highlighted": { act: { hover: "item" }, draw: () => comboboxOpen() },
  "combobox/empty": { draw: () => comboboxInside() },
  "combobox/chips": { draw: () => comboboxChips(["chip", "plain"]) },
  "combobox/no-chips": { draw: () => comboboxChips([]) },
  "combobox/chips-invalid": { draw: () => comboboxChips(["chip"], { "aria-invalid": true }) },
  "combobox/chips-focus": { act: { focus: "typed" }, draw: () => comboboxChips(["plain"]) },
  "combobox/button": { draw: () => comboboxButton() },
  sonner: { draw: () => <Sonners kind="default" whole={false} /> },
  ...Object.fromEntries(
    (["success", "info", "warning", "error", "loading"] as const).map((kind) => [
      `sonner/${kind}`,
      { draw: () => <Sonners kind={kind} whole={kind === "success"} /> },
    ]),
  ),
  sidebar: { draw: () => sidebar({}) },
  "sidebar/right": { draw: () => sidebar({ side: "right" }) },
  "sidebar/floating": { draw: () => sidebar({ variant: "floating" }) },
  "sidebar/inset": { draw: () => sidebar({ variant: "inset" }) },
  "sidebar/icons": { draw: () => sidebar({ collapsible: "icon" }, false) },
  "sidebar/floating-icons": { draw: () => sidebar({ collapsible: "icon", variant: "floating" }, false) },
  "sidebar/inset-closed": { draw: () => withSidebar(<Sb.Sidebar variant="inset" />, false) },
  "sidebar/rows": {
    draw: () =>
      sidebarRows(
        <>
          {sidebarRow("small", { size: "sm" }, <Sb.SidebarMenuAction data-part="small-action"><CopyIcon /></Sb.SidebarMenuAction>)}
          {sidebarRow("large", { size: "lg" }, <Sb.SidebarMenuBadge data-part="large-badge"><Say part="large-badge-text" /></Sb.SidebarMenuBadge>)}
          {sidebarRow("outline", { variant: "outline" })}
          {sidebarRow("disabled", { disabled: true })}
        </>,
      ),
  },
  "sidebar/row-hover": { act: { hover: "rest" }, draw: () => sidebarRows(sidebarRow("rest")) },
  "sidebar/outline-hover": { act: { hover: "rest" }, draw: () => sidebarRows(sidebarRow("rest", { variant: "outline" })) },
  "sidebar/row-focus": { act: { focus: "rest" }, draw: () => sidebarRows(sidebarRow("rest")) },
  "sidebar/skeleton": { draw: () => sidebarWaiting() },
}

/** Gives parts that a component makes by itself their names: by a selector, and the text in them. */
function Marked({ marks, children }: { marks: Record<string, string>; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    for (const [name, selector] of Object.entries(marks)) {
      const found = ref.current!.querySelector<HTMLElement | SVGElement>(selector)
      if (!found) throw new Error(`no ${selector}`)
      found.dataset.part = name
      if (name === "root") found.dataset.root = ""
    }
  })
  return <div ref={ref} style={{ width: "fit-content" }}>{children}</div>
}

/** What a day, the name of a weekday and a week's number say: 10 px wide, as `Small` of the kit's cases. */
const Small = ({ part }: { part: string }) => (
  <div data-part={part} data-text="" style={{ width: 10, flex: "none", margin: "0 auto" }}>
    1
  </div>
)

const january = (day: number) => new Date(2026, 0, day)
const cell = (day: string) => `[data-day="${day}"]`

function calendar(props: ComponentProps<typeof Calendar>, days: string[], more: Record<string, string> = {}, act?: Act): Case {
  const marks: Record<string, string> = { root: '[data-slot="calendar"]', ...more }
  for (const day of days) {
    marks[`calendar-cell ${day}`] = cell(day)
    // A day that is hidden is a cell without a button.
    marks[`calendar-day ${day}`] = `${cell(day)} > button`
  }
  if (act?.hover) {
    const day = act.hover
    act = { hover: `calendar-day ${day}` }
  }
  const own = new Set(days)
  const iso = (date: Date) => `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`
  const words: never = {
    formatCaption: (date: Date) => props.captionLayout ? "" : <Say part={`caption-text ${iso(date)}`} />,
    formatWeekdayName: (date: Date) => date.getDay() === 1 ? <Small part="weekday-text" /> : "1",
    formatDay: (date: Date) => own.has(iso(date)) ? <Small part={`day-text ${iso(date)}`} /> : "1",
    formatWeekNumber: (week: number) => week === 2 ? <Small part="week-text" /> : "1",
    formatMonthDropdown: (date: Date) => date.getMonth() === 0 ? <Say part="month-text" /> : "Words",
    formatYearDropdown: (date: Date) => date.getFullYear() === 2026 ? <Say part="year-text" /> : "Words",
  } as never
  return {
    act,
    draw: () => (
      <Marked marks={marks}>
        <Calendar defaultMonth={january(1)} today={january(14)} formatters={words} {...props} style={{ margin: 24 }} />
      </Marked>
    ),
  }
}

const nav = { "calendar-previous": ".rdp-button_previous", "calendar-next": ".rdp-button_next" }
const dates: Record<string, Case> = {
  calendar: calendar(
    { mode: "single", selected: january(20), disabled: [january(6)] },
    ["2025-12-28", "2026-01-06", "2026-01-07", "2026-01-14", "2026-01-20"],
    { ...nav, "calendar-caption": ".rdp-month_caption", "calendar-weekday 1": ".rdp-weekday:nth-child(2)", "calendar-week 1": ".rdp-week:nth-child(2)" },
  ),
  // The one that is chosen is today, and the last of its week.
  "calendar/today": calendar(
    { mode: "single", selected: january(17), today: january(17), startMonth: january(1), endMonth: january(31), fixedWeeks: true },
    ["2026-01-17"], nav,
  ),
  "calendar/hover": calendar({ mode: "single", selected: january(20) }, ["2026-01-07"], {}, { hover: "2026-01-07" }),
  "calendar/selected-hover": calendar({ mode: "single", selected: january(20) }, ["2026-01-20"], {}, { hover: "2026-01-20" }),
  "calendar/keyboard": calendar({ mode: "single", selected: january(20), autoFocus: true }, ["2026-01-20", "2026-01-21"]),
  "calendar/multiple": calendar({ mode: "multiple", selected: [january(6), january(7)] }, ["2026-01-06", "2026-01-07"]),
  "calendar/range": calendar(
    { mode: "range", selected: { from: january(9), to: january(20) } },
    ["2026-01-09", "2026-01-10", "2026-01-11", "2026-01-14", "2026-01-20"],
  ),
  "calendar/range-hover": calendar(
    { mode: "range", selected: { from: january(9), to: january(20) } },
    ["2026-01-12"], {}, { hover: "2026-01-12" },
  ),
  "calendar/range-one": calendar({ mode: "range", selected: { from: january(9), to: january(9) } }, ["2026-01-09"]),
  "calendar/range-today": calendar(
    { mode: "range", selected: { from: january(14), to: january(16) } },
    ["2026-01-14", "2026-01-15"],
  ),
  "calendar/range-off": calendar(
    { mode: "range", selected: { from: january(27), to: new Date(2026, 1, 3) } },
    ["2026-01-31"],
  ),
  "calendar/two": calendar(
    { mode: "range", numberOfMonths: 2, selected: { from: january(27), to: new Date(2026, 1, 3) } },
    [], {
      ...nav, "calendar-month 2026-01": ".rdp-month:nth-of-type(1)", "calendar-month 2026-02": ".rdp-month:nth-of-type(2)",
    },
  ),
  "calendar/weeks": calendar(
    { mode: "single", showWeekNumber: true, selected: january(4) }, ["2026-01-04", "2026-01-05"],
    { "calendar-week-number 2": ".rdp-week:nth-child(2) .rdp-week_number" },
  ),
  "calendar/dropdown": calendar(
    { mode: "single", captionLayout: "dropdown", selected: january(20) }, ["2026-01-20"],
    { ...nav, "calendar-months": ".rdp-dropdown_root:nth-child(1) > .rdp-caption_label", "calendar-years": ".rdp-dropdown_root:nth-child(2) > .rdp-caption_label" },
  ),
  "calendar/cells": calendar({ mode: "single", selected: january(20), className: "[--cell-size:--spacing(11)]" }, ["2026-01-20"], nav),
}

const slides = (orientation: "horizontal" | "vertical", style: object, basis?: string): Case => ({
  draw: () => (
    <Cs.Carousel data-part="root" data-root="" orientation={orientation} opts={{ align: "start" }} style={style}>
      <Cs.CarouselContent data-part="content-row" style={orientation === "vertical" ? { height: 100 } : undefined}>
        {["one", "two", "three"].map((name) => (
          <Cs.CarouselItem key={name} data-part={name} style={basis ? { flexBasis: basis } : undefined}>
            <Say part={`${name}-text`} />
          </Cs.CarouselItem>
        ))}
      </Cs.CarouselContent>
      <Cs.CarouselPrevious data-part="previous" />
      <Cs.CarouselNext data-part="next" />
    </Cs.Carousel>
  ),
})
Object.assign(dates, {
  carousel: slides("horizontal", { width: 200, margin: 72 }),
  "carousel/half": slides("horizontal", { width: 200, margin: 72 }, "50%"),
  "carousel/vertical": slides("vertical", { width: 200, margin: 72 }),
})

export const cases: Record<string, Case> = {
  ...menus("dropdown"),
  ...menus("context"),
  command: { draw: () => command() },
  "command/empty": {
    draw: () =>
      command(
        <Cmd.CommandEmpty data-part="empty">
          <Say part="empty-text" />
        </Cmd.CommandEmpty>,
      ),
  },
  "command/dialog": {
    draw: () => (
      <Cmd.CommandDialog open modal={false}>
        <Cmd.Command data-part="command" value="one">
          <Cmd.CommandInput data-part="input" placeholder="Words" />
          <Cmd.CommandList data-part="list">
            <Cmd.CommandGroup data-part="group">
              <Cmd.CommandItem data-part="selected" value="one">
                <Say part="selected-text" />
              </Cmd.CommandItem>
            </Cmd.CommandGroup>
          </Cmd.CommandList>
        </Cmd.Command>
      </Cmd.CommandDialog>
    ),
  },
  tabs: tabs("default", "horizontal"),
  "tabs/hover": tabs("default", "horizontal", { hover: "rest" }),
  "tabs/focus": tabs("default", "horizontal", { focus: "active" }),
  "tabs/vertical": tabs("default", "vertical"),
  "tabs/line": tabs("line", "horizontal"),
  "tabs/line-vertical": tabs("line", "vertical"),
  ...button(),
  dialog: { draw: () => dialog },
  "alert-dialog": { draw: () => alert("default", false) },
  "alert-dialog/media": { draw: () => alert("default", true) },
  "alert-dialog/sm": { draw: () => alert("sm", false) },
  "alert-dialog/sm-media": { draw: () => alert("sm", true) },
  toast: { draw: () => <Toasts kinds={[undefined]} /> },
  "toast/success": { draw: () => <Toasts kinds={["success"]} /> },
  "toast/info": { draw: () => <Toasts kinds={["info"]} /> },
  "toast/warning": { draw: () => <Toasts kinds={["warning"]} /> },
  "toast/error": { draw: () => <Toasts kinds={["error"]} /> },
  "toast/loading": { draw: () => <Toasts kinds={["loading"]} /> },
  "toast/stack": { draw: () => <Toasts kinds={["info", "info", "info"]} /> },
  "toast/stack-open": { act: { hover: "content" }, draw: () => <Toasts kinds={["info", "info", "info"]} /> },
  tooltip: { draw: () => tooltip("top") },
  "tooltip/bottom": { draw: () => tooltip("bottom") },
  "tooltip/left": { draw: () => tooltip("left") },
  "tooltip/right": { draw: () => tooltip("right") },
  popover: {
    draw: () => (
      <P.Popover open>
        <P.PopoverTrigger data-part="trigger" style={trigger} />
        <P.PopoverContent data-part="content" data-root="">
          <P.PopoverHeader data-part="header">
            <P.PopoverTitle>
              <Say part="title-text" />
            </P.PopoverTitle>
            <P.PopoverDescription>
              <Say part="description-text" />
            </P.PopoverDescription>
          </P.PopoverHeader>
          <Say part="body-text" />
        </P.PopoverContent>
      </P.Popover>
    ),
  },
  "hover-card": {
    draw: () => (
      <H.HoverCard open>
        <H.HoverCardTrigger data-part="trigger" style={trigger} />
        <H.HoverCardContent data-part="content" data-root="">
          <Say part="content-text" />
        </H.HoverCardContent>
      </H.HoverCard>
    ),
  },
  ...controls,
  ...fields,
  ...chat,
  ...places,
  ...small,
  ...panels,
  ...dates,
  ...charts,
}
