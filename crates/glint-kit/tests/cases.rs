//! What `shadcn/app/src/cases.tsx` draws with shadcn's own components, drawn with the kit's: the
//! same cases, and the same names for the parts. `shadcn.rs` compares the two, and the gallery
//! (`examples/gallery.rs`) shows them side by side.

#[path = "cases/charts.rs"]
pub mod charts;

use glint_kit::Icon;
use glint_kit::accordion::{Accordion, AccordionContent, AccordionItem, AccordionTrigger};
use glint_kit::alert::{Alert, AlertAction, AlertDescription, AlertTitle, AlertVariant};
use glint_kit::alert_dialog::{
    AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader,
    AlertDialogMedia, AlertDialogSize, AlertDialogTitle, alert_dialog_action, alert_dialog_cancel,
};
use glint_kit::aspect_ratio::AspectRatio;
use glint_kit::attachment::{
    Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentGroup,
    AttachmentMedia, AttachmentMediaVariant, AttachmentOrientation, AttachmentSize,
    AttachmentState, AttachmentTitle, AttachmentTrigger, attachment_action,
};
use glint_kit::avatar::{
    Avatar, AvatarBadge, AvatarFallback, AvatarGroup, AvatarGroupCount, AvatarImage, AvatarSize,
};
use glint_kit::badge::{Badge, BadgeVariant};
use glint_kit::breadcrumb::{
    Breadcrumb, BreadcrumbEllipsis, BreadcrumbItem, BreadcrumbLink, BreadcrumbList, BreadcrumbPage,
    BreadcrumbSeparator,
};
use glint_kit::bubble::{
    Bubble, BubbleAlign, BubbleContent, BubbleGroup, BubbleReactions, BubbleReactionsSide,
    BubbleVariant,
};
use glint_kit::button::{Button, ButtonSize, ButtonVariant};
use glint_kit::button_group::{
    ButtonGroup, ButtonGroupOrientation, ButtonGroupSeparator, ButtonGroupText,
};
use glint_kit::calendar::{Calendar, CalendarCaption, CalendarMatcher, CalendarRange};
use glint_kit::card::{
    Card, CardAction, CardContent, CardDescription, CardFooter, CardHeader, CardSize, CardTitle,
};
use glint_kit::carousel::{
    Carousel, CarouselAlign, CarouselContent, CarouselItem, CarouselNext, CarouselOptions,
    CarouselOrientation, CarouselPrevious,
};
use glint_kit::checkbox::Checkbox;
use glint_kit::code_block::{
    CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton, CodeBlockFooter,
    CodeBlockHeader, CodeBlockLine, CodeBlockLineVariant, CodeBlockSize, CodeBlockTitle,
    CodeBlockVariant,
};
use glint_kit::collapsible::{Collapsible, CollapsibleContent, CollapsibleTrigger};
use glint_kit::combobox::{
    ComboboxChip, ComboboxChips, ComboboxChipsInput, ComboboxContent, ComboboxEmpty, ComboboxGroup,
    ComboboxInput, ComboboxItem, ComboboxLabel, ComboboxList, ComboboxSeparator, ComboboxTrigger,
    ComboboxValue,
};
use glint_kit::command::{
    Command, CommandDialog, CommandEmpty, CommandGroup, CommandHeading, CommandInput, CommandItem,
    CommandList, CommandSeparator, CommandShortcut,
};
use glint_kit::dialog::{
    DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle,
};
use glint_kit::drawer::{
    DrawerContent, DrawerDescription, DrawerDirection, DrawerFooter, DrawerHeader, DrawerTitle,
};
use glint_kit::empty::{
    Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle,
};
use glint_kit::field::{
    Field, FieldChoice, FieldContent, FieldDescription, FieldError, FieldGroup, FieldLabel,
    FieldLegend, FieldLegendVariant, FieldSeparator, FieldSet, FieldTitle,
};
use glint_kit::hover_card::HoverCardContent;
use glint_kit::input::Input;
use glint_kit::input_group::{
    InputGroup, InputGroupAddon, InputGroupAddonAlign, InputGroupButton, InputGroupButtonSize,
    InputGroupInput, InputGroupText, InputGroupTextarea,
};
use glint_kit::input_otp::{InputOtp, InputOtpGroup, InputOtpSeparator, InputOtpSlot};
use glint_kit::item::{
    Item, ItemActions, ItemContent, ItemDescription, ItemFooter, ItemGroup, ItemHeader, ItemMedia,
    ItemMediaVariant, ItemSeparator, ItemSize, ItemTitle, ItemVariant,
};
use glint_kit::kbd::{Kbd, KbdGroup};
use glint_kit::label::Label;
use glint_kit::marker::{Marker, MarkerContent, MarkerIcon, MarkerVariant};
use glint_kit::menu::{
    MenuContent, MenuItem, MenuItemVariant, MenuLabel, MenuLook, MenuSeparator, MenuShortcut,
};
use glint_kit::menubar::{Menubar, MenubarTrigger};
use glint_kit::message::{
    Message, MessageAlign, MessageAvatar, MessageContent, MessageFooter, MessageGroup,
    MessageHeader,
};
use glint_kit::message_scroller::{MessageScroller, MessageScrollerButton, MessageScrollerState};
use glint_kit::native_select::{
    NativeSelect, NativeSelectOptGroup, NativeSelectOption, NativeSelectSize,
};
use glint_kit::navigation_menu::{
    NavigationMenu, NavigationMenuContent, NavigationMenuItem, NavigationMenuLink,
    NavigationMenuList, NavigationMenuPositioner, NavigationMenuTrigger,
};
use glint_kit::pagination::{
    Pagination, PaginationContent, PaginationEllipsis, PaginationItem, PaginationLink,
    PaginationNext, PaginationPrevious,
};
use glint_kit::popover::{PopoverContent, PopoverDescription, PopoverHeader, PopoverTitle};
use glint_kit::progress::{Progress, ProgressLabel, ProgressValue};
use glint_kit::questionnaire::{
    Questionnaire, QuestionnaireActions, QuestionnaireChoice, QuestionnaireChoiceDefinition,
    QuestionnaireChoiceDescription, QuestionnaireChoices, QuestionnaireDescription,
    QuestionnaireError, QuestionnaireInput, QuestionnaireInputDefinition, QuestionnaireItem,
    QuestionnaireItemDefinition, QuestionnaireProgress, QuestionnaireShortcutMode,
    QuestionnaireState, QuestionnaireTitle, questionnaire_next, questionnaire_previous,
    questionnaire_skip, questionnaire_submit,
};
use glint_kit::radio_group::{RadioGroup, RadioGroupItem};
use glint_kit::resizable::{
    ResizableHandle, ResizableOrientation, ResizablePanel, ResizablePanelGroup,
};
use glint_kit::scroll_area::{ScrollArea, ScrollBar};
use glint_kit::select::{
    Select, SelectContent, SelectGroup, SelectItem, SelectLabel, SelectSeparator, SelectSize,
    SelectTrigger, SelectValue,
};
use glint_kit::separator::Separator;
use glint_kit::sheet::{
    SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetSide, SheetTitle,
};
use glint_kit::sidebar::{
    Sidebar, SidebarCollapsible, SidebarContent, SidebarFooter, SidebarGroup, SidebarGroupAction,
    SidebarGroupContent, SidebarGroupLabel, SidebarHeader, SidebarInput, SidebarInset, SidebarMenu,
    SidebarMenuAction, SidebarMenuBadge, SidebarMenuButton, SidebarMenuButtonSize,
    SidebarMenuButtonVariant, SidebarMenuItem, SidebarMenuSkeleton, SidebarMenuSub,
    SidebarMenuSubButton, SidebarMenuSubButtonSize, SidebarMenuSubItem, SidebarProvider,
    SidebarSeparator, SidebarSide, SidebarTrigger, SidebarVariant,
};
use glint_kit::skeleton::Skeleton;
use glint_kit::slider::{Slider, SliderOrientation};
use glint_kit::sonner::{self, SonnerToast};
use glint_kit::spinner::Spinner;
use glint_kit::switch::{Switch, SwitchSize};
use glint_kit::table::{
    Table, TableBody, TableCaption, TableCell, TableFooter, TableHead, TableHeader, TableRow,
};
use glint_kit::tabs::{Tabs, TabsContent, TabsList, TabsTrigger, TabsVariant};
use glint_kit::textarea::Textarea;
use glint_kit::toast::{
    TOAST_WIDTH, Toast, ToastContent, ToastDescription, ToastIcon, ToastTitle, ToastType,
    toast_action, toast_close, toast_words,
};
use glint_kit::toggle::{Toggle, ToggleSize, ToggleVariant};
use glint_kit::toggle_group::{ToggleGroup, ToggleGroupItem, ToggleGroupOrientation};
use glint_kit::tooltip::TooltipContent;
use glint_kit::trace::{
    Trace, TraceButton, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger,
    TraceDescription, TraceIcon, TraceLine, TraceStatus, TraceTitle,
};
use gpui_kit::assets::IconName;
use gpui_kit::base::Placement;
use gpui_kit::base::input::{InputState, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Axis, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, Styled, Window, canvas, div, fill, px, relative,
};
use jiff::civil::{Date, Weekday, date};

/// What the text and the icons of a case are drawn as.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    /// Words and icons, for a person to look at.
    Shown,
    /// A box each, filled with the color it would have, for the test to read.
    Boxes,
}

/// A width in which every case fits, and a height.
pub const ROOM: (f32, f32) = (400., 400.);

/// The box that stands for a word, by itself.
pub fn ink(name: &'static str) -> impl IntoElement {
    Say {
        name,
        ink: Ink::Boxes,
    }
}

/// The case `name` of `nova.json`, or none when the kit has no such component yet. A highlighted
/// submenu's row is without its submenu: that is another surface ([`submenu`]).
pub fn draw(name: &str, ink: Ink, cx: &App) -> Option<AnyElement> {
    let (component, state) = name.split_once('/').unwrap_or((name, ""));
    let case = match component {
        "dropdown-menu" | "context-menu" => menu(MenuLook::Menu, state, ink),
        "menubar" if state.starts_with("names") => menubar(state, ink),
        "menubar" => menu(MenuLook::Menubar, state, ink),
        "command" => command(state, ink),
        "tabs" => tabs(state, ink),
        "button" => button(state, ink),
        "dialog" => dialog(ink),
        "alert-dialog" => alert_dialog(state, ink),
        // A stack is alive: `toast.rs`.
        "toast" if state.starts_with("stack") => return None,
        "toast" => toast(state, ink, cx),
        "tooltip" => tooltip(state, ink),
        "popover" => popover(ink),
        "hover-card" => part(HoverCardContent::new(), "content")
            .child(Say {
                name: "content-text",
                ink,
            })
            .into_any_element(),
        "button-group" => button_group(state, ink),
        "checkbox" => checkbox(state),
        "switch" => switch(state),
        "radio-group" => radio_group(state),
        "toggle" => toggle(state, ink),
        "badge" => badge(state, ink),
        "avatar" => avatar(state, ink),
        "separator" => separator(state, ink),
        "progress" => progress(state, ink),
        "spinner" => column().child(Spinner::new()).into_any_element(),
        "empty" => empty(state, ink),
        "alert" => alert(state, ink),
        "card" => card(state, ink),
        "kbd" => kbd(state, ink),
        "input" => input(state),
        "textarea" => textarea(state),
        "input-group" => input_group(state, ink),
        "label" => column()
            .child(
                part(Label::new(), "label")
                    .disabled(state == "disabled")
                    .child(Say {
                        name: "label-text",
                        ink,
                    }),
            )
            .into_any_element(),
        "field" => field(state, ink, cx),
        "select" => select(state, ink),
        "message" => message(state, ink),
        "bubble" => bubble(state, ink),
        "attachment" => attachment(state, ink),
        "marker" => marker(state, ink),
        "collapsible" => column()
            .child(
                part(Collapsible::new("collapsible"), "collapsible")
                    .default_open(true)
                    .trigger(part(CollapsibleTrigger::new(), "trigger").child(Say {
                        name: "trigger-text",
                        ink,
                    }))
                    .content(part(CollapsibleContent::new(), "content").child(Say {
                        name: "content-text",
                        ink,
                    })),
            )
            .into_any_element(),
        "trace" => trace(state, ink),
        "code-block" => code_block(state, ink),
        "questionnaire" => Asked(state.into(), ink).into_any_element(),
        "message-scroller" => Scrolls.into_any_element(),
        "table" => table(ink),
        "breadcrumb" => breadcrumb(ink),
        "scroll-area" => scroll_area(state),
        "accordion" => accordion(state, ink),
        "aspect-ratio" => column()
            .child(
                part(AspectRatio::new(16. / 9.), "box")
                    .w(px(160.))
                    .bg(glint_kit::tokens::colors(cx).muted)
                    .child(Say {
                        name: "box-text",
                        ink,
                    }),
            )
            .into_any_element(),
        "input-otp" => input_otp(state),
        "item" => item(state, ink),
        "native-select" => native_select(state),
        "pagination" => pagination(state, ink),
        "resizable" => resizable(state, ink),
        "skeleton" => column()
            .child(part(Skeleton::new(), "line").w(px(200.)).h(px(14.)))
            .child(part(Skeleton::new(), "round").size(px(35.)).rounded_full())
            .into_any_element(),
        "slider" => slider(state),
        "toggle-group" => toggle_group(state, ink),
        "sheet" => sheet(state, ink),
        "drawer" => drawer(state, ink),
        "navigation-menu" => navigation_menu(state, ink),
        "combobox" => combobox(state, ink),
        "sonner" => sonner(state, ink, cx),
        "sidebar" => sidebar(state, ink),
        "calendar" => calendar(state, ink),
        "carousel" => carousel(state, ink),
        "chart" => return charts::chart(state, ink),
        _ => return None,
    };
    Some(case)
}

/// Names a part as `data-part` does.
fn part<E: InteractiveElement>(element: E, name: &'static str) -> E {
    element.debug_selector(|| name.into())
}

/// Words that are 40 px wide whatever the font.
#[derive(IntoElement)]
struct Say {
    name: &'static str,
    ink: Ink,
}

impl RenderOnce for Say {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // As a text measures its line: `line_height_in_pixels` would round it.
        let style = window.text_style();
        let rem = window.rem_size();
        let line = style.line_height.to_pixels(style.font_size, rem);
        let words = part(div(), self.name).flex_none().w(px(40.)).h(line);
        match self.ink {
            Ink::Shown => words
                .flex()
                .justify_center()
                .whitespace_nowrap()
                .child("Words"),
            Ink::Boxes => {
                let set = text_name(
                    self.name,
                    style.font_size.to_pixels(rem).as_f32(),
                    line.as_f32(),
                    style.font_weight.0,
                );
                words.child(div().debug_selector(|| set).size_full().child(ink_box()))
            }
        }
    }
}

/// The words of an empty field. The measured boxes are the frame's.
#[derive(IntoElement)]
struct Placeholder(Ink);

impl RenderOnce for Placeholder {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let line = div().w_full().h(glint_kit::tokens::TEXT_SM.1);
        match self.0 {
            Ink::Shown => line
                .text_color(glint_kit::tokens::colors(cx).muted_foreground)
                .child("Words"),
            Ink::Boxes => line,
        }
    }
}

/// What a probe is called that found itself in text of this size, line height and weight.
pub fn text_name(part: &str, size: f32, line: f32, weight: f32) -> String {
    // A tenth of a rem is no whole number of bits.
    format!("{part} {size:.2}/{line:.2} {weight}")
}

/// An icon a person puts into a component.
#[derive(IntoElement)]
struct Picture {
    name: &'static str,
    icon: IconName,
    ink: Ink,
}

impl RenderOnce for Picture {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        part(div(), self.name).flex_none().child(match self.ink {
            Ink::Shown => glint_kit::Icon::new(self.icon).into_any_element(),
            Ink::Boxes => div()
                .size(glint_kit::tokens::rem(1.))
                .child(ink_box())
                .into_any_element(),
        })
    }
}

/// Fills its parent with the color text has there, which carries the opacity of what is around.
fn ink_box() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, (), window, _| {
            let color = window.text_style().color;
            window.paint_quad(fill(bounds, color));
        },
    )
    .size_full()
}

fn menu(look: MenuLook, state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let picture = |name| Picture {
        name,
        icon: IconName::Copy,
        ink,
    };
    let row = |name: &'static str| {
        part(MenuItem::new(name), name)
            .look(look)
            .highlighted(state.strip_suffix("-highlighted") == Some(name))
    };
    let item = || {
        let lit = state == "item-highlighted";
        row("item")
            .child(picture("item-icon"))
            .child(say("item-text"))
            .child(MenuShortcut::new().highlighted(lit).child(say("item-key")))
    };
    let destructive = || {
        row("destructive")
            .variant(MenuItemVariant::Destructive)
            .child(picture("destructive-icon"))
            .child(say("destructive-text"))
    };
    let checkbox = || {
        row("checkbox")
            .checked(Some(true))
            .child(say("checkbox-text"))
    };
    let radio = || row("radio").checked(Some(true)).child(say("radio-text"));
    let sub = || row("sub").opens_submenu(true).child(say("sub-text"));
    let content = part(MenuContent::new(), "content").w(px(200.));
    match state {
        "item-highlighted" => content.child(item()),
        "destructive-highlighted" => content.child(destructive()),
        "checkbox-highlighted" => content.child(checkbox()),
        "radio-highlighted" => content.child(radio()),
        "sub-highlighted" => content.child(sub()),
        _ => content
            .child(
                part(MenuLabel::new(), "label")
                    .look(look)
                    .child(say("label-text")),
            )
            .child(item())
            .child(row("inset").inset(true).child(say("inset-text")))
            .child(part(MenuSeparator::new(), "separator"))
            .child(destructive())
            .child(row("disabled").disabled(true).child(say("disabled-text")))
            .child(checkbox())
            .child(
                row("unchecked")
                    .checked(Some(false))
                    .child(say("unchecked-text")),
            )
            .child(radio())
            .child(sub())
            .child(
                part(MenuLabel::new(), "label-inset")
                    .look(look)
                    .inset(true)
                    .child(say("label-inset-text")),
            ),
    }
    .into_any_element()
}

/// The surface of the submenu in `sub-highlighted`, with its one row.
pub fn submenu(width: Pixels, ink: Ink) -> AnyElement {
    part(MenuContent::new().submenu(true), "sub-content")
        .w(width)
        .child(part(MenuItem::new("sub-item"), "sub-item").child(Say {
            name: "sub-item-text",
            ink,
        }))
        .into_any_element()
}

fn command(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let picture = |name| Picture {
        name,
        icon: IconName::File,
        ink,
    };
    let row = |name: &'static str| part(CommandItem::new(name), name);
    let field = part(CommandInput::new(), "input-frame").child(
        // A line as high as the text of a field is, with its placeholder for a person.
        Placeholder(ink),
    );
    let list = part(CommandList::new("list"), "list");
    if state == "dialog" {
        return part(CommandDialog::new(), "dialog")
            .child(
                part(Command::new(), "command").child(field).child(
                    list.child(
                        part(CommandGroup::new(), "group").child(
                            row("selected")
                                .selected(true)
                                .in_dialog(true)
                                .child(say("selected-text")),
                        ),
                    ),
                ),
            )
            .into_any_element();
    }
    let list = if state == "empty" {
        list.child(part(CommandEmpty::new(), "empty").child(say("empty-text")))
    } else {
        list.child(
            part(CommandGroup::new(), "group")
                .child(part(CommandHeading::new(), "heading").child(say("heading-text")))
                .child(
                    row("item")
                        .child(picture("item-icon"))
                        .child(say("item-text")),
                )
                .child(
                    row("selected")
                        .selected(true)
                        .child(picture("selected-icon"))
                        .child(say("selected-text"))
                        .shortcut(say("selected-key")),
                )
                .child(row("checked").checked(true).child(say("checked-text"))),
        )
        .child(part(CommandSeparator::new(), "separator"))
        .child(
            part(CommandGroup::new(), "second-group").child(
                row("disabled")
                    .disabled(true)
                    .child(say("disabled-text"))
                    // The same key, given as a part of its own.
                    .shortcut(CommandShortcut::new().child(say("disabled-key"))),
            ),
        )
    };
    part(Command::new(), "command")
        .w(px(300.))
        .h(px(320.))
        .child(field)
        .child(list)
        .into_any_element()
}

fn tabs(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let picture = |name| Picture {
        name,
        icon: IconName::File,
        ink,
    };
    let (variant, orientation) = match state {
        "vertical" => (TabsVariant::Default, Axis::Vertical),
        "line" => (TabsVariant::Line, Axis::Horizontal),
        "line-vertical" => (TabsVariant::Line, Axis::Vertical),
        _ => (TabsVariant::Default, Axis::Horizontal),
    };
    let tab = |name: &'static str| part(TabsTrigger::new(name), name);
    part(Tabs::new(), "tabs")
        .orientation(orientation)
        .w(px(200.))
        .child(
            part(TabsList::new("tab-list"), "list")
                .variant(variant)
                .orientation(orientation)
                .child(tab("active").active(true).child(say("active-text")))
                .child(
                    tab("rest")
                        .icon_start(picture("rest-icon"))
                        .child(say("rest-text")),
                )
                .child(
                    tab("disabled")
                        .disabled(true)
                        .child(say("disabled-text"))
                        .icon_end(picture("disabled-icon")),
                ),
        )
        .child(part(TabsContent::new(), "content").child(say("content-text")))
        .into_any_element()
}

const VARIANTS: [(&str, &str, ButtonVariant); 6] = [
    ("default", "default-text", ButtonVariant::Default),
    ("outline", "outline-text", ButtonVariant::Outline),
    ("secondary", "secondary-text", ButtonVariant::Secondary),
    ("ghost", "ghost-text", ButtonVariant::Ghost),
    (
        "destructive",
        "destructive-text",
        ButtonVariant::Destructive,
    ),
    ("link", "link-text", ButtonVariant::Link),
];

fn button(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let one = |name: &'static str| part(Button::new(name), name);
    let column = part(div(), "buttons")
        .w(px(200.))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(8.));
    if let Some(size) = state.strip_prefix("size-") {
        let (size, square) = match size {
            "default" => (ButtonSize::Default, false),
            "xs" => (ButtonSize::Xs, false),
            "sm" => (ButtonSize::Sm, false),
            "lg" => (ButtonSize::Lg, false),
            "icon" => (ButtonSize::Icon, true),
            "icon-xs" => (ButtonSize::IconXs, true),
            "icon-sm" => (ButtonSize::IconSm, true),
            _ => (ButtonSize::IconLg, true),
        };
        if square {
            return column
                .child(one("square").size(size).icon(IconName::File))
                .into_any_element();
        }
        return column
            .child(one("plain").size(size).child(say("plain-text")))
            .child(
                one("start")
                    .size(size)
                    .icon_start(IconName::File)
                    .child(say("start-text")),
            )
            .child(
                one("end")
                    .size(size)
                    .child(say("end-text"))
                    .icon_end(IconName::Copy),
            )
            .into_any_element();
    }
    if let Some((variant, _)) = state.split_once('-') {
        let (.., variant) = VARIANTS
            .into_iter()
            .find(|(name, ..)| *name == variant)
            .expect("a variant");
        return column
            .child(one("rest").variant(variant).child(say("rest-text")))
            .into_any_element();
    }
    column
        .children(VARIANTS.map(|(name, text, variant)| {
            one(name)
                .variant(variant)
                .disabled(state == "disabled")
                .open(state == "open")
                .invalid(state == "invalid")
                .child(say(text))
        }))
        .into_any_element()
}

fn dialog(ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    part(DialogContent::new(), "content")
        .on_close(|_, _, _| {})
        .child(
            part(DialogHeader::new(), "header")
                .child(DialogTitle::new().child(say("title-text")))
                .child(DialogDescription::new().child(say("description-text"))),
        )
        .child(say("body-text"))
        .child(
            part(DialogFooter::new(), "footer")
                .child(
                    part(Button::new("cancel"), "cancel")
                        .variant(ButtonVariant::Outline)
                        .child(say("cancel-text")),
                )
                .child(part(Button::new("ok"), "ok").child(say("ok-text"))),
        )
        .into_any_element()
}

fn alert_dialog(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let size = if state.starts_with("sm") {
        AlertDialogSize::Sm
    } else {
        AlertDialogSize::Default
    };
    let media = part(AlertDialogMedia::new(IconName::File), "media");
    part(AlertDialogContent::new(), "content")
        .size(size)
        .child(
            part(AlertDialogHeader::new(), "header")
                .size(size)
                .when(state.ends_with("media"), |header| header.media(media))
                .child(AlertDialogTitle::new().child(say("title-text")))
                .child(AlertDialogDescription::new().child(say("description-text"))),
        )
        .child(
            part(AlertDialogFooter::new(), "footer")
                .size(size)
                .child(part(alert_dialog_cancel("cancel"), "cancel").child(say("cancel-text")))
                .child(part(alert_dialog_action("ok"), "ok").child(say("ok-text"))),
        )
        .into_any_element()
}

fn toast(state: &str, ink: Ink, cx: &App) -> AnyElement {
    let say = |name| Say { name, ink };
    let kind = match state {
        "success" => Some(ToastType::Success),
        "info" => Some(ToastType::Info),
        "warning" => Some(ToastType::Warning),
        "error" => Some(ToastType::Error),
        "loading" => Some(ToastType::Loading),
        _ => None,
    };
    part(Toast::new("toast"), "content")
        .w(TOAST_WIDTH)
        .child(
            ToastContent::new()
                .children(kind.map(|kind| part(ToastIcon::new(kind), "icon")))
                .child(
                    toast_words()
                        .child(ToastTitle::new().child(say("title-text")))
                        .child(ToastDescription::new().child(say("description-text"))),
                )
                .child(part(toast_action("action"), "action").child(say("action-text")))
                .child(part(toast_close("close", cx), "close")),
        )
        .into_any_element()
}

fn tooltip(state: &str, ink: Ink) -> AnyElement {
    let side = match state {
        "bottom" => Placement::Bottom,
        "left" => Placement::Left,
        "right" => Placement::Right,
        _ => Placement::Top,
    };
    // As wide as its words, not as the page.
    div()
        .flex()
        .child(
            part(TooltipContent::new(), "content")
                .side(side)
                .child(Say {
                    name: "content-text",
                    ink,
                }),
        )
        .into_any_element()
}

fn popover(ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    part(PopoverContent::new(), "content")
        .child(
            part(PopoverHeader::new(), "header")
                .child(PopoverTitle::new().child(say("title-text")))
                .child(PopoverDescription::new().child(say("description-text"))),
        )
        .child(say("body-text"))
        .into_any_element()
}

/// Controls in a column, 12 px apart.
fn column() -> gpui_kit::Div {
    part(div(), "root")
        .w(px(300.))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(12.))
}

fn button_group(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let one = |name: &'static str, variant| part(Button::new(name), name).variant(variant);
    let group = part(ButtonGroup::new("group"), "group");
    let column = column().gap_0();
    let group = match state {
        "" | "vertical" => group
            .child(one("first", ButtonVariant::Outline).child(say("first-text")))
            .child(one("middle", ButtonVariant::Outline).child(say("middle-text")))
            .child(one("last", ButtonVariant::Outline).child(say("last-text"))),
        "separator" | "vertical-separator" => group
            .child(one("first", ButtonVariant::Secondary).child(say("first-text")))
            .child(part(ButtonGroupSeparator::new(), "separator"))
            .child(one("last", ButtonVariant::Secondary).child(say("last-text"))),
        _ => group
            .child(
                part(ButtonGroup::new("inner"), "inner")
                    .child(
                        part(ButtonGroupText::new(), "words")
                            .icon(IconName::File)
                            .child(say("words-text")),
                    )
                    .child(one("button", ButtonVariant::Outline).child(say("button-text"))),
            )
            .child(
                part(ButtonGroup::new("other"), "other")
                    .child(one("alone", ButtonVariant::Outline).child(say("alone-text"))),
            ),
    };
    let orientation = if state.starts_with("vertical") {
        ButtonGroupOrientation::Vertical
    } else {
        ButtonGroupOrientation::Horizontal
    };
    column
        .child(group.orientation(orientation))
        .into_any_element()
}

fn checkbox(state: &str) -> AnyElement {
    let one = |name: &'static str| part(Checkbox::new(name), name);
    if let Some(on) = state.strip_suffix("-focus") {
        return column()
            .child(one("rest").checked(on == "on"))
            .into_any_element();
    }
    column()
        .children([("off", false), ("on", true)].map(|(name, on)| {
            one(name)
                .checked(on)
                .disabled(state == "disabled")
                .invalid(state == "invalid")
        }))
        .into_any_element()
}

fn switch(state: &str) -> AnyElement {
    let one = |name: &'static str| part(Switch::new(name), name);
    if let Some(on) = state.strip_suffix("-focus") {
        return column()
            .child(one("rest").checked(on == "on"))
            .into_any_element();
    }
    let all = [
        ("off", SwitchSize::Default, false),
        ("on", SwitchSize::Default, true),
        ("small-off", SwitchSize::Sm, false),
        ("small-on", SwitchSize::Sm, true),
    ];
    column()
        .children(all.map(|(name, size, on)| {
            one(name)
                .size(size)
                .checked(on)
                .disabled(state == "disabled")
                .invalid(state == "invalid")
        }))
        .into_any_element()
}

fn radio_group(state: &str) -> AnyElement {
    let one = |name: &'static str| part(RadioGroupItem::new(name), name);
    let group = part(RadioGroup::new("group"), "group");
    if let Some(on) = state.strip_suffix("-focus") {
        return column()
            .child(group.child(one("rest").checked(on == "on")))
            .into_any_element();
    }
    column()
        .child(
            group.children([("off", false), ("on", true)].map(|(name, on)| {
                one(name)
                    .checked(on)
                    .disabled(state == "disabled")
                    .invalid(state == "invalid")
            })),
        )
        .into_any_element()
}

fn toggle(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let one = |name: &'static str| part(Toggle::new(name), name);
    if let Some(size) = state.strip_prefix("size-") {
        let size = match size {
            "sm" => ToggleSize::Sm,
            "lg" => ToggleSize::Lg,
            _ => ToggleSize::Default,
        };
        return column()
            .child(one("square").size(size).icon(IconName::Search))
            .child(
                one("start")
                    .size(size)
                    .icon_start(IconName::File)
                    .child(say("start-text")),
            )
            .child(
                one("end")
                    .size(size)
                    .outline()
                    .child(say("end-text"))
                    .icon_end(IconName::Copy),
            )
            .into_any_element();
    }
    if let Some((variant, _)) = state.split_once('-') {
        let variant = if variant == "outline" {
            ToggleVariant::Outline
        } else {
            ToggleVariant::Default
        };
        return column()
            .child(one("rest").variant(variant).child(say("rest-text")))
            .into_any_element();
    }
    let all = [
        ("default", "default-text", ToggleVariant::Default),
        ("outline", "outline-text", ToggleVariant::Outline),
    ];
    column()
        .children(all.map(|(name, text, variant)| {
            one(name)
                .variant(variant)
                .pressed(state == "pressed")
                .disabled(state == "disabled")
                .invalid(state == "invalid")
                .child(say(text))
        }))
        .into_any_element()
}

fn badge(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let one = |name: &'static str| part(Badge::new(), name);
    let variant = |variant| match variant {
        ButtonVariant::Default => BadgeVariant::Default,
        ButtonVariant::Outline => BadgeVariant::Outline,
        ButtonVariant::Secondary => BadgeVariant::Secondary,
        ButtonVariant::Ghost => BadgeVariant::Ghost,
        ButtonVariant::Destructive => BadgeVariant::Destructive,
        ButtonVariant::Link => BadgeVariant::Link,
    };
    if state == "icons" {
        return column()
            .child(
                one("start")
                    .icon_start(IconName::File)
                    .child(say("start-text")),
            )
            .child(
                one("end")
                    .outline()
                    .child(say("end-text"))
                    .icon_end(IconName::Copy),
            )
            .into_any_element();
    }
    if let Some((name, _)) = state.split_once('-') {
        let (.., of) = VARIANTS
            .into_iter()
            .find(|(known, ..)| *known == name)
            .expect("a variant");
        return column()
            .child(
                one("rest")
                    .variant(variant(of))
                    .on_click("rest", |_, _, _| {})
                    .child(say("rest-text")),
            )
            .into_any_element();
    }
    column()
        .children(VARIANTS.map(|(name, text, of)| {
            one(name)
                .variant(variant(of))
                .invalid(state == "invalid")
                .child(say(text))
        }))
        .into_any_element()
}

/// A gray square, as the original's.
fn picture() -> gpui_kit::ImageSource {
    let square = b"<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'>\
        <rect width='8' height='8' fill='gray'/></svg>";
    std::sync::Arc::new(gpui_kit::Image::from_bytes(
        gpui_kit::ImageFormat::Svg,
        square.to_vec(),
    ))
    .into()
}

fn avatar(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let size = match state {
        "sm" => AvatarSize::Sm,
        "lg" => AvatarSize::Lg,
        _ => AvatarSize::Default,
    };
    let one = |name: &'static str| part(Avatar::new(), name).size(size);
    column()
        .child(
            one("avatar")
                .fallback(part(AvatarFallback::new(), "fallback").child(say("fallback-text")))
                .badge(part(AvatarBadge::new(), "badge").icon(IconName::File)),
        )
        .child(one("pictured").image(part(AvatarImage::new(picture()), "image")))
        .child(
            part(AvatarGroup::new(), "group")
                .child(one("first").fallback(part(AvatarFallback::new(), "first-letters")))
                .child(one("second").fallback(part(AvatarFallback::new(), "second-letters")))
                .count(part(AvatarGroupCount::new(), "count").child(say("count-text")))
                .count(part(AvatarGroupCount::new(), "count-icon").icon(IconName::File)),
        )
        .into_any_element()
}

fn separator(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    if state.is_empty() {
        return column()
            .child(part(Separator::new(), "separator"))
            .into_any_element();
    }
    column()
        .child(
            part(div(), "row")
                .flex()
                .items_start()
                .h(px(30.))
                .gap(px(8.))
                .child(say("before-text"))
                .child(part(Separator::vertical(), "separator"))
                .child(say("after-text")),
        )
        .into_any_element()
}

fn progress(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let progress = part(Progress::new("progress"), "progress").w(px(300.));
    column()
        .child(if state == "alone" {
            progress.value(75.)
        } else {
            progress
                .value(40.)
                .label(ProgressLabel::new().child(say("label-text")))
                .shown(ProgressValue::new().child(say("value-text")))
        })
        .into_any_element()
}

fn empty(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let variant = if state == "icon" {
        EmptyMediaVariant::Icon
    } else {
        EmptyMediaVariant::Default
    };
    column()
        .child(
            part(Empty::new(), "empty")
                .child(
                    part(EmptyHeader::new(), "header")
                        .child(
                            part(EmptyMedia::new(), "media")
                                .variant(variant)
                                .icon(IconName::File),
                        )
                        .child(EmptyTitle::new().child(say("title-text")))
                        .child(EmptyDescription::new().child(say("description-text"))),
                )
                .child(
                    part(EmptyContent::new(), "content")
                        .child(say("content-text"))
                        .child(say("more-text")),
                ),
        )
        .into_any_element()
}

fn alert(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let variant = if state.starts_with("destructive") {
        AlertVariant::Destructive
    } else {
        AlertVariant::Default
    };
    let alert = part(Alert::new("alert"), "alert")
        .variant(variant)
        .title(AlertTitle::new().child(say("title-text")))
        .description(AlertDescription::new().child(say("description-text")));
    column()
        .child(if state.ends_with("whole") {
            alert.icon(IconName::File).action(
                part(AlertAction::new(), "action").child(
                    part(Button::new("button"), "button")
                        .xsmall()
                        .child(say("button-text")),
                ),
            )
        } else {
            alert
        })
        .into_any_element()
}

fn card(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let size = if state.starts_with("sm") {
        CardSize::Sm
    } else {
        CardSize::Default
    };
    let whole = state.ends_with("whole");
    let header = part(CardHeader::new(), "header").title(CardTitle::new().child(say("title-text")));
    let header = if whole {
        header
            .description(CardDescription::new().child(say("description-text")))
            .action(part(CardAction::new(), "action").child(say("action-text")))
    } else {
        header
    };
    let card = part(Card::new(), "card")
        .size(size)
        .w(px(300.))
        .header(header)
        .child(part(CardContent::new(), "body").child(say("body-text")));
    column()
        .child(if whole {
            card.footer(part(CardFooter::new(), "footer").child(say("footer-text")))
        } else {
            card
        })
        .into_any_element()
}

fn kbd(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let key = |name: &'static str| part(Kbd::new(), name);
    if state == "tooltip" {
        return div()
            .flex()
            .child(
                part(TooltipContent::new(), "content")
                    .child(say("content-text"))
                    .kbd(key("key").child(say("key-text"))),
            )
            .into_any_element();
    }
    column()
        .child(key("key").child(say("key-text")))
        .child(
            part(KbdGroup::new(), "keys")
                .child(key("empty-key"))
                .child(key("icon-key").icon(IconName::File)),
        )
        .into_any_element()
}

/// Where the text of the field of a case is: a field paints it itself, and gives it no name.
#[derive(Default)]
pub struct Words(pub Option<gpui_kit::Bounds<Pixels>>);
impl gpui_kit::Global for Words {}

/// Draws a field over its text, in a state.
type Draw<S> = Box<dyn Fn(&gpui_kit::Entity<S>, &str) -> AnyElement>;

/// A field over a text that lives as long as its window shows it.
#[derive(IntoElement)]
struct Line(Draw<InputState>, String);

impl RenderOnce for Line {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("text", cx, |window, cx| {
            let text = InputState::new(window, cx);
            match self.1.as_str() {
                "clear" => text.default_value("one"),
                name if name.contains("chips") => text,
                _ => text.placeholder("Words"),
            }
        });
        div().size_full().child(self.0(&state, &self.1)).child(
            // Painted after the field, so it knows where its text went.
            canvas(
                |_, _, _| (),
                move |_, (), _, cx| {
                    let place = state.read(cx).text_bounds();
                    cx.set_global(Words(place));
                },
            )
            .absolute(),
        )
    }
}

/// The same with a text of many lines.
#[derive(IntoElement)]
struct Lines(Draw<TextareaState>, String);

impl RenderOnce for Lines {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("text", cx, |window, cx| {
            TextareaState::new(window, cx).placeholder("Words")
        });
        div().size_full().child(self.0(&state, &self.1)).child(
            canvas(
                |_, _, _| (),
                move |_, (), _, cx| {
                    let place = state.read(cx).text_bounds();
                    cx.set_global(Words(place));
                },
            )
            .absolute(),
        )
    }
}

fn input(state: &str) -> AnyElement {
    let draw = move |text: &gpui_kit::Entity<InputState>, state: &str| {
        part(Input::new(text), "rest")
            .disabled(state == "disabled")
            .invalid(state.starts_with("invalid"))
            .into_any_element()
    };
    column()
        .child(Line(Box::new(draw), state.into()))
        .into_any_element()
}

fn textarea(state: &str) -> AnyElement {
    let draw = move |text: &gpui_kit::Entity<TextareaState>, state: &str| {
        part(Textarea::new(text), "rest")
            .disabled(state == "disabled")
            .invalid(state == "invalid")
            .into_any_element()
    };
    column()
        .child(Lines(Box::new(draw), state.into()))
        .into_any_element()
}

fn input_group(state: &str, ink: Ink) -> AnyElement {
    use InputGroupAddonAlign as Align;
    fn over_and_under(group: InputGroup, ink: Ink) -> InputGroup {
        let say = |name| Say { name, ink };
        group
            .addon(
                part(InputGroupAddon::new(), "start")
                    .align(Align::BlockStart)
                    .child(say("start-text")),
            )
            .addon(
                part(InputGroupAddon::new(), "end")
                    .align(Align::BlockEnd)
                    .child(say("end-text")),
            )
    }
    let say = move |name| Say { name, ink };
    match state {
        "buttons" => {
            let draw = move |text: &gpui_kit::Entity<InputState>, _: &str| {
                part(InputGroup::new(), "group")
                    .input(part(InputGroupInput::new(text), "rest"))
                    .addon(
                        part(InputGroupAddon::new(), "end")
                            .align(Align::InlineEnd)
                            .button(
                                part(InputGroupButton::new("button"), "button")
                                    .icon(IconName::File)
                                    .child(say("button-text")),
                            )
                            .button(
                                part(InputGroupButton::new("square"), "square")
                                    .size(InputGroupButtonSize::IconXs)
                                    .icon(IconName::Copy),
                            ),
                    )
                    .addon(
                        part(InputGroupAddon::new(), "start")
                            .kbd(part(Kbd::new(), "key").child(say("key-text"))),
                    )
                    .into_any_element()
            };
            column()
                .child(div().w_full().child(Line(Box::new(draw), String::new())))
                .child(
                    part(InputGroupButton::new("small"), "small")
                        .size(InputGroupButtonSize::Sm)
                        .icon(IconName::File)
                        .child(say("small-text")),
                )
                .child(
                    part(InputGroupButton::new("small-square"), "small-square")
                        .size(InputGroupButtonSize::IconSm)
                        .icon(IconName::Copy),
                )
                .into_any_element()
        }
        "blocks" => {
            let draw = move |text: &gpui_kit::Entity<InputState>, _: &str| {
                over_and_under(part(InputGroup::new(), "group"), ink)
                    .input(part(InputGroupInput::new(text), "rest"))
                    .into_any_element()
            };
            column()
                .child(Line(Box::new(draw), String::new()))
                .into_any_element()
        }
        "textarea" => {
            let draw = move |text: &gpui_kit::Entity<TextareaState>, _: &str| {
                over_and_under(part(InputGroup::new(), "group"), ink)
                    .textarea(part(InputGroupTextarea::new(text), "rest"))
                    .into_any_element()
            };
            column()
                .child(Lines(Box::new(draw), String::new()))
                .into_any_element()
        }
        _ => {
            let draw = move |text: &gpui_kit::Entity<InputState>, state: &str| {
                part(InputGroup::new(), "group")
                    .input(
                        part(InputGroupInput::new(text), "rest")
                            .disabled(state == "disabled")
                            .invalid(state.starts_with("invalid")),
                    )
                    .addon(
                        part(InputGroupAddon::new(), "start")
                            .icon(IconName::Search)
                            .child(InputGroupText::new().child(say("start-text"))),
                    )
                    .addon(
                        part(InputGroupAddon::new(), "end")
                            .align(Align::InlineEnd)
                            .child(say("end-text")),
                    )
                    .into_any_element()
            };
            column()
                .child(Line(Box::new(draw), state.into()))
                .into_any_element()
        }
    }
}

/// A card to pick, with a box in it that has the keyboard's focus when the case says so.
#[derive(IntoElement)]
struct Choice {
    on: bool,
    ink: Ink,
}

impl RenderOnce for Choice {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = window.use_keyed_state("box", cx, |_, cx| cx.focus_handle().tab_stop(true));
        let focus = focus.read(cx).clone();
        let say = |name| Say {
            name,
            ink: self.ink,
        };
        part(
            FieldChoice::new(
                "choice",
                part(Field::new(), "field")
                    .horizontal()
                    .content(
                        part(FieldContent::new(), "content")
                            .title(part(FieldTitle::new(), "title").child(say("title-text")))
                            .description(
                                part(FieldDescription::new(), "description")
                                    .child(say("description-text")),
                            ),
                    )
                    .choice(
                        part(Checkbox::new("box"), "box")
                            .checked(self.on)
                            .track_focus(&focus),
                    ),
            ),
            "rest",
        )
        .checked(self.on)
        .track_focus(&focus)
    }
}

fn field(state: &str, ink: Ink, _: &App) -> AnyElement {
    let say = |name| Say { name, ink };
    let label = || part(FieldLabel::new(), "label").child(say("label-text"));
    let control = |name: &'static str| part(div(), name).h(px(28.));
    let one = |name: &'static str| part(Field::new(), name);
    let help = |name| part(FieldDescription::new(), "description").child(say(name));
    match state {
        "" | "disabled" => column().child(
            one("field")
                .disabled(state == "disabled")
                .label(label())
                .child(control("control")),
        ),
        "horizontal" => column().child(
            one("field")
                .horizontal()
                .label(label())
                .child(control("control").w(px(100.))),
        ),
        "responsive" | "responsive-wide" => {
            let field = one("field")
                .responsive("field")
                .label(label())
                .child(control("control").w(px(100.)));
            column().child(if state == "responsive" {
                field.into_any_element()
            } else {
                part(FieldGroup::new(), "group")
                    .w(px(396.))
                    .child(field)
                    .into_any_element()
            })
        }
        "whole" | "invalid" => column().child(
            one("field")
                .invalid(state == "invalid")
                .label(FieldLabel::new().child(say("label-text")))
                .child(control("control"))
                .description(help("description-text"))
                .error(part(FieldError::new(), "error").child(say("error-text"))),
        ),
        "set" => column().child(
            part(FieldSet::new(), "set")
                .w_full()
                .legend(part(FieldLegend::new(), "legend").child(say("legend-text")))
                .description(help("description-text"))
                .child(
                    part(FieldGroup::new(), "group")
                        .child(one("first").child(control("control")))
                        .child(
                            part(FieldSeparator::new(), "separator").child(say("separator-text")),
                        )
                        .group(
                            part(FieldGroup::new(), "inner")
                                .child(one("second").child(control("second-control")))
                                .child(one("third").child(control("third-control"))),
                        ),
                ),
        ),
        "set-label" => column().child(
            part(FieldSet::new(), "set")
                .w_full()
                .legend(
                    part(FieldLegend::new(), "legend")
                        .variant(FieldLegendVariant::Label)
                        .child(say("legend-text")),
                )
                .choices(
                    part(RadioGroup::new("group"), "group")
                        .child(part(RadioGroupItem::new("on"), "on").checked(true)),
                )
                .child(control("control")),
        ),
        _ => column().child(Choice {
            on: state == "choice-on",
            ink,
        }),
    }
    .into_any_element()
}

fn select(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    if state.starts_with("open") {
        // The parts by themselves; a list that is open is in `select.rs`.
        return part(SelectContent::new(), "content")
            .w(px(200.))
            .child(
                part(SelectGroup::new(), "group")
                    .child(part(SelectLabel::new(), "label").child(say("label-text")))
                    .child(part(SelectItem::new("one"), "item").child(say("item-text")))
                    .child(
                        part(SelectItem::new("two"), "picked")
                            .picked(true)
                            .active(true)
                            .child(Picture {
                                name: "picked-icon",
                                icon: IconName::Copy,
                                ink,
                            })
                            .child(say("picked-text")),
                    ),
            )
            .child(part(SelectSeparator::new(), "separator"))
            .child(
                part(SelectGroup::new(), "second-group").child(
                    part(SelectItem::new("three"), "disabled")
                        .disabled(true)
                        .child(say("disabled-text")),
                ),
            )
            .into_any_element();
    }
    if state == "focus" {
        // The one that is alive: the parts' own trigger has no focus by itself.
        return column()
            .child(
                div().debug_selector(|| "rest".into()).child(
                    Select::new("rest")
                        .selected(0)
                        .value(say("rest-text"))
                        .option(glint_kit::select::SelectOption::new("Words")),
                ),
            )
            .into_any_element();
    }
    let one = |name: &'static str, text: &'static str, size| {
        part(SelectTrigger::new(name), name)
            .size(size)
            .disabled(state == "disabled")
            .invalid(state == "invalid")
            .placeholder(state == "placeholder")
            .child(SelectValue::new().child(say(text)))
    };
    column()
        .child(one("rest", "rest-text", SelectSize::Default))
        .when(state != "hover", |column| {
            column.child(one("small", "small-text", SelectSize::Sm))
        })
        .into_any_element()
}

fn message(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let align = if state == "end" {
        MessageAlign::End
    } else {
        MessageAlign::Start
    };
    let bubble = |name: &'static str, words: &'static str, text: &'static str| {
        part(Bubble::new(), name)
            .variant(if state == "ghost" {
                BubbleVariant::Ghost
            } else {
                BubbleVariant::Muted
            })
            .content(part(BubbleContent::new(), words).child(say(text)))
    };
    column()
        .child(
            part(MessageGroup::new(), "group")
                .w_full()
                .child(
                    part(Message::new(), "message")
                        .align(align)
                        .avatar(part(MessageAvatar::new(), "avatar").child(say("avatar-text")))
                        .content(
                            part(MessageContent::new(), "content")
                                .header(
                                    part(MessageHeader::new(), "header").child(say("header-text")),
                                )
                                .bubble(bubble("bubble", "words", "words-text"))
                                .footer(
                                    part(MessageFooter::new(), "footer").child(say("footer-text")),
                                ),
                        ),
                )
                .child(
                    part(Message::new(), "second")
                        .align(align)
                        .avatar(part(MessageAvatar::new(), "second-avatar"))
                        .content(part(MessageContent::new(), "second-content").bubble(bubble(
                            "second-bubble",
                            "second-words",
                            "second-text",
                        ))),
                ),
        )
        .into_any_element()
}

/// Every way a bubble looks: its name, its words' and theirs.
const BUBBLES: [(BubbleVariant, &str, &str, &str); 7] = {
    use BubbleVariant as Is;
    [
        (Is::Default, "default", "default-words", "default-text"),
        (
            Is::Secondary,
            "secondary",
            "secondary-words",
            "secondary-text",
        ),
        (Is::Muted, "muted", "muted-words", "muted-text"),
        (Is::Tinted, "tinted", "tinted-words", "tinted-text"),
        (Is::Outline, "outline", "outline-words", "outline-text"),
        (Is::Ghost, "ghost", "ghost-words", "ghost-text"),
        (
            Is::Destructive,
            "destructive",
            "destructive-words",
            "destructive-text",
        ),
    ]
};

fn bubble(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let group = || part(BubbleGroup::new(), "group").w_full();
    match state {
        "" => column().child(
            group().children(BUBBLES.map(|(variant, name, words, text)| {
                part(Bubble::new(), name)
                    .variant(variant)
                    .content(part(BubbleContent::new(), words).child(say(text)))
            })),
        ),
        "wide" => column().child(
            group().children(
                BUBBLES
                    .into_iter()
                    .filter(|(variant, ..)| {
                        matches!(variant, BubbleVariant::Muted | BubbleVariant::Ghost)
                    })
                    .map(|(variant, name, words, text)| {
                        part(Bubble::new(), name)
                            .variant(variant)
                            .align(BubbleAlign::End)
                            .content(
                                part(BubbleContent::new(), words)
                                    .child(div().w(px(600.)).child(say(text))),
                            )
                    }),
            ),
        ),
        "reactions" | "reactions-top" => {
            let top = state == "reactions-top";
            column().child(
                part(Bubble::new(), "bubble")
                    .variant(BubbleVariant::Muted)
                    .content(
                        part(BubbleContent::new(), "words")
                            .child(div().w(px(160.)).child(say("words-text"))),
                    )
                    .reactions(
                        part(BubbleReactions::new(), "reactions")
                            .side(if top {
                                BubbleReactionsSide::Top
                            } else {
                                BubbleReactionsSide::Bottom
                            })
                            .align(if top {
                                BubbleAlign::Start
                            } else {
                                BubbleAlign::End
                            })
                            .child(say("reactions-text")),
                    ),
            )
        }
        _ => {
            let named = state.strip_suffix("-hover").unwrap_or("muted");
            let variant = BUBBLES.iter().find(|(_, name, ..)| *name == named);
            column().child(
                part(Bubble::new(), "bubble")
                    .variant(variant.map_or(BubbleVariant::Muted, |(variant, ..)| *variant))
                    .content(
                        part(BubbleContent::new(), "rest")
                            .on_click("rest", |_, _, _| ())
                            .child(say("rest-text")),
                    ),
            )
        }
    }
    .into_any_element()
}

fn attachment(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let title = |name| part(AttachmentTitle::new(), "title").child(say(name));
    let file = || part(Attachment::new("file"), "file");
    match state {
        "hover" | "focus" => column().child(
            part(Attachment::new("rest"), "rest")
                .size(AttachmentSize::Sm)
                .content(part(AttachmentContent::new(), "content").title(title("title-text")))
                .trigger(part(
                    AttachmentTrigger::new("trigger", |_, _, _| ()),
                    "trigger",
                )),
        ),
        "group" => column().child(
            part(AttachmentGroup::new("group"), "group")
                .w_full()
                .children(
                    [
                        ("one", "one-text"),
                        ("two", "two-text"),
                        ("three", "three-text"),
                    ]
                    .map(|(name, text)| {
                        part(Attachment::new(name), name)
                            .size(AttachmentSize::Sm)
                            .content(
                                AttachmentContent::new()
                                    .title(AttachmentTitle::new().child(say(text))),
                            )
                    }),
                ),
        ),
        "bare" => column().child(
            file()
                .orientation(AttachmentOrientation::Vertical)
                .size(AttachmentSize::Sm)
                .media(part(AttachmentMedia::new(), "media").icon(IconName::File)),
        ),
        _ => {
            let image = state.starts_with("image");
            let vertical = state.starts_with("vertical");
            column().child(
                file()
                    .state(match state.rsplit('/').next().unwrap_or(state) {
                        "idle" => AttachmentState::Idle,
                        "uploading" | "image-uploading" => AttachmentState::Uploading,
                        "processing" => AttachmentState::Processing,
                        "error" => AttachmentState::Error,
                        _ => AttachmentState::Done,
                    })
                    .size(match state {
                        "sm" => AttachmentSize::Sm,
                        "xs" | "vertical-xs" => AttachmentSize::Xs,
                        _ if image => AttachmentSize::Sm,
                        _ => AttachmentSize::Default,
                    })
                    .orientation(if vertical {
                        AttachmentOrientation::Vertical
                    } else {
                        AttachmentOrientation::Horizontal
                    })
                    .media(
                        part(AttachmentMedia::new(), "media")
                            .variant(if image {
                                AttachmentMediaVariant::Image
                            } else {
                                AttachmentMediaVariant::Icon
                            })
                            .icon(IconName::File),
                    )
                    .content(
                        part(AttachmentContent::new(), "content")
                            .title(title("title-text"))
                            .description(
                                part(AttachmentDescription::new(), "description")
                                    .child(say("description-text")),
                            ),
                    )
                    .actions(
                        part(AttachmentActions::new(), "actions").child(
                            part(attachment_action("action"), "action").icon(IconName::Copy),
                        ),
                    ),
            )
        }
    }
    .into_any_element()
}

fn marker(state: &str, ink: Ink) -> AnyElement {
    column()
        .child(
            part(Marker::new(), "marker")
                .variant(match state {
                    "separator" => MarkerVariant::Separator,
                    "border" => MarkerVariant::Border,
                    _ => MarkerVariant::Default,
                })
                .icon(part(MarkerIcon::new(IconName::File), "icon"))
                .content(part(MarkerContent::new(), "content").child(Say {
                    name: "content-text",
                    ink,
                })),
        )
        .into_any_element()
}

/// The names of a step's parts: its own, its icon, its title and the words, and what is beside
/// them.
type Step = [&'static str; 6];
const LINE: Step = [
    "line",
    "line-icon",
    "line-title",
    "line-text",
    "line-description",
    "line-detail",
];
const INNER: Step = [
    "inner",
    "inner-icon",
    "inner-title",
    "inner-text",
    "inner-description",
    "inner-detail",
];

fn step([line, icon, title, text, description, detail]: Step, ink: Ink) -> TraceLine {
    let say = |name| Say { name, ink };
    // A test finds an icon by what it shows, so two steps have two.
    let shows = match line {
        "running" => IconName::Search,
        "pending" | "inner" => IconName::Copy,
        _ => IconName::File,
    };
    part(TraceLine::new(), line)
        .icon(part(TraceIcon::new(shows), icon))
        .title(part(TraceTitle::new(), title).child(say(text)))
        .description(part(TraceDescription::new(), description).child(say(detail)))
}

fn trace(state: &str, ink: Ink) -> AnyElement {
    let whole = || part(Trace::new(), "trace");
    let error = state.contains("error").then_some(TraceStatus::Error);
    match state {
        "" => column().child(
            whole()
                .child(step(LINE, ink))
                .child(
                    step(
                        [
                            "running",
                            "running-icon",
                            "running-title",
                            "running-text",
                            "running-description",
                            "running-detail",
                        ],
                        ink,
                    )
                    .status(TraceStatus::Running),
                )
                .child(
                    step(
                        [
                            "error",
                            "error-icon",
                            "error-title",
                            "error-text",
                            "error-description",
                            "error-detail",
                        ],
                        ink,
                    )
                    .status(TraceStatus::Error),
                )
                .child(
                    step(
                        [
                            "pending",
                            "pending-icon",
                            "pending-title",
                            "pending-text",
                            "pending-description",
                            "pending-detail",
                        ],
                        ink,
                    )
                    .status(TraceStatus::Pending),
                ),
        ),
        "hover" | "error-hover" | "focus" => column().child(whole().child(part(
            TraceButton::new("rest", step(LINE, ink).status(error), |_, _, _| ()),
            "rest",
        ))),
        _ => column().child(
            // Each case opens and closes by itself.
            part(TraceCollapsible::new(format!("steps {state}")), "steps")
                .default_open(state == "open")
                .trigger(
                    part(TraceCollapsibleTrigger::new(), "rest")
                        .line(step(LINE, ink).status(error)),
                )
                .content(TraceCollapsibleContent::new().child(whole().child(step(INNER, ink)))),
        ),
    }
    .into_any_element()
}

fn code_block(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let lines = |content: CodeBlockContent| {
        content
            .line(part(CodeBlockLine::new(), "one").child(say("one-text")))
            .line(part(CodeBlockLine::new(), "two").child(say("two-text")))
    };
    let content = || part(CodeBlockContent::new(), "content");
    let actions = || {
        part(CodeBlockActions::new(), "actions")
            .button(part(CodeBlockCopyButton::new("copy", "Words"), "copy"))
    };
    let small = state.starts_with("sm");
    let block = |name: &'static str| {
        part(CodeBlock::new(name), name)
            .variant(if state == "destructive" {
                CodeBlockVariant::Destructive
            } else {
                CodeBlockVariant::Default
            })
            .size(if small {
                CodeBlockSize::Sm
            } else {
                CodeBlockSize::Default
            })
    };
    match state {
        "numbered" => column().child(
            block("code").content(
                [
                    (CodeBlockLineVariant::Default, "default", "default-text"),
                    (CodeBlockLineVariant::Added, "added", "added-text"),
                    (CodeBlockLineVariant::Removed, "removed", "removed-text"),
                    (
                        CodeBlockLineVariant::Highlighted,
                        "highlighted",
                        "highlighted-text",
                    ),
                ]
                .into_iter()
                .fold(
                    content().line_numbers(true),
                    |content, (variant, name, text)| {
                        content.line(
                            part(CodeBlockLine::new(), name)
                                .variant(variant)
                                .child(say(text)),
                        )
                    },
                ),
            ),
        ),
        "bare" | "bare-hover" | "sm-hover" | "focus" => {
            column().child(block("rest").content(lines(content())).actions(actions()))
        }
        _ => column().child(
            block("rest")
                .header(
                    part(CodeBlockHeader::new(), "header")
                        .title(part(CodeBlockTitle::new(), "title").child(say("title-text")))
                        .actions(actions()),
                )
                .content(lines(content()))
                .when(state != "plain" && state != "destructive", |block| {
                    block.footer(part(CodeBlockFooter::new(), "footer").child(say("footer-text")))
                }),
        ),
    }
    .into_any_element()
}

/// The second question of three, the last one, or one that is answered with words, over an answer
/// that lives as long as its window shows it.
#[derive(IntoElement)]
struct Asked(String, Ink);

impl RenderOnce for Asked {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self(state, ink) = self;
        let written = state.starts_with("input");
        let last = ["multiple", "invalid"].contains(&&*state);
        let multiple = state == "multiple";
        let disabled = state == "input-disabled";
        // Each state is another set of questions.
        let questions = window.use_keyed_state(state.clone(), cx, |window, cx| {
            if written {
                let text = cx.new(|cx| InputState::new(window, cx).placeholder("Words"));
                let input =
                    QuestionnaireInputDefinition::new(text, "Words").with_disabled(disabled);
                let item = QuestionnaireItemDefinition::new("only", "Words").with_input(input);
                return QuestionnaireState::new(vec![item], cx).expect("one question");
            }
            let items = ["first", "second", "third"].map(|name| {
                let refused = state == "invalid" && name == "third";
                QuestionnaireItemDefinition::new(name, "Words")
                    .with_validator(move |_| if refused { Err("No".into()) } else { Ok(()) })
                    .with_multiple(multiple)
                    .with_choices([
                        QuestionnaireChoiceDefinition::new("on", "Words")
                            .with_default_selected(true),
                        QuestionnaireChoiceDefinition::new("rest", "Words"),
                        QuestionnaireChoiceDefinition::new("off", "Words").with_disabled(true),
                    ])
            });
            let mut questions = QuestionnaireState::new(items.into(), cx)
                .expect("three questions")
                .with_shortcuts(QuestionnaireShortcutMode::Numbers)
                .with_current_item(if last { "third" } else { "second" })
                .expect("one of them");
            if state == "invalid" {
                questions.submit(window, cx);
                window.blur(cx);
            }
            questions
        });
        let say = |name| Say { name, ink };
        let whole = part(Questionnaire::new(&questions), "questionnaire");
        if written {
            let text = questions.read(cx).item_definition("only");
            let text = text.and_then(|item| Some(item.input()?.state().clone()));
            return column().child(
                whole
                    .child(
                        part(QuestionnaireItem::new(&questions, "only"), "item")
                            .child(part(QuestionnaireInput::new(&questions, "only"), "rest")),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |_, (), _, cx| {
                                let place = text.and_then(|text| text.read(cx).text_bounds());
                                cx.set_global(Words(place));
                            },
                        )
                        .absolute(),
                    ),
            );
        }
        let name = if last { "third" } else { "second" };
        let choice =
            |value: &'static str| part(QuestionnaireChoice::new(&questions, name, value), value);
        column().child(
            whole
                .child(part(QuestionnaireProgress::new(), "progress").child(say("progress-text")))
                .child(
                    part(QuestionnaireItem::new(&questions, name), "item")
                        .title(part(QuestionnaireTitle::new(), "title").child(say("title-text")))
                        .when(last, |item| {
                            item.description(
                                part(QuestionnaireDescription::new(), "description")
                                    .child(say("description-text")),
                            )
                        })
                        .child(
                            part(QuestionnaireChoices::new(), "choices")
                                .child(choice("on").child(say("on-text")).description(
                                    QuestionnaireChoiceDescription::new().child(say("on-detail")),
                                ))
                                .child(choice("rest").child(say("rest-text")))
                                .child(choice("off").child(say("off-text"))),
                        )
                        .when(state == "invalid", |item| {
                            item.child(
                                part(QuestionnaireError::new(), "error").child(say("error-text")),
                            )
                        }),
                )
                .child(
                    part(QuestionnaireActions::new(&questions), "buttons")
                        .previous(
                            part(questionnaire_previous(&questions), "previous")
                                .child(say("previous-text")),
                        )
                        .skip(part(questionnaire_skip(&questions), "skip").child(say("skip-text")))
                        .next(part(questionnaire_next(&questions), "next").child(say("next-text")))
                        .submit(
                            part(questionnaire_submit(&questions), "submit")
                                .child(say("submit-text")),
                        ),
                ),
        )
    }
}

/// A conversation that does not fit, at its start.
#[derive(IntoElement)]
struct Scrolls;

impl RenderOnce for Scrolls {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("scrolls", cx, |_, cx| {
            let mut state = MessageScrollerState::new(3, cx);
            state.scroll_to_item(0, cx);
            state
        });
        let button = MessageScrollerButton::new().with(|button| part(button, "button"));
        part(div(), "root").w(px(300.)).h(px(200.)).child(
            part(
                MessageScroller::new("scroller", state, |ix, _, _| match ix {
                    0 => part(div(), "one").w(px(100.)).h(px(40.)),
                    1 => part(div(), "two").w(px(100.)).h(px(40.)),
                    _ => div().h(px(400.)),
                }),
                "scroller",
            )
            .button(button),
        )
    }
}

/// Two rows under a head, with a sum and a caption.
fn table(ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let row = |name: &'static str, ix, text: &'static str| {
        part(TableRow::new(name, ix), name)
            .child(TableCell::new(1).w(px(100.)).child(say(text)))
            .child(TableCell::new(2))
    };
    let table = part(Table::new("table"), "table")
        .caption(part(TableCaption::new("caption"), "caption").child(say("caption-text")))
        .header(
            part(TableHeader::new("header"), "header").row(
                part(TableRow::new("head-row", 1), "head-row")
                    .child(
                        part(TableHead::new(1), "head")
                            .w(px(100.))
                            .child(say("head-text")),
                    )
                    .child(TableHead::new(2)),
            ),
        )
        .body(
            part(TableBody::new("body"), "body")
                .row(
                    part(TableRow::new("rest", 2), "rest")
                        .child(
                            part(TableCell::new(1), "cell")
                                .w(px(100.))
                                .child(say("cell-text")),
                        )
                        .child(part(TableCell::new(2), "second-cell").child(say("second-text"))),
                )
                .row(row("selected", 3, "selected-text").selected(true))
                .row(row("last", 4, "last-text")),
        )
        .footer(part(TableFooter::new("footer"), "footer").row(row("sum", 5, "sum-text")));
    column().child(table).into_any_element()
}

fn breadcrumb(ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let list = part(BreadcrumbList::new(), "list")
        .child(
            part(BreadcrumbItem::new(), "item").child(
                part(BreadcrumbLink::new("rest"), "rest")
                    .on_click(|_, _, _| ())
                    .child(say("rest-text")),
            ),
        )
        .child(BreadcrumbSeparator::new())
        .child(BreadcrumbItem::new().child(part(BreadcrumbEllipsis::new(), "ellipsis")))
        .child(part(BreadcrumbSeparator::new(), "separator"))
        .child(
            BreadcrumbItem::new()
                .child(part(BreadcrumbPage::new(), "page").child(say("page-text"))),
        );
    column()
        .child(part(Breadcrumb::new(), "breadcrumb").child(list))
        .into_any_element()
}

/// What does not fit in its place, downwards or both ways.
fn scroll_area(state: &str) -> AnyElement {
    let both = state == "both";
    // Each state scrolls by itself.
    let area = part(ScrollArea::new(format!("area {state}")), "area")
        .w(px(200.))
        .h(px(100.))
        .rounded(px(7.))
        .focusable(state == "focus")
        .child(
            part(div(), "inside")
                .w(px(if both { 400. } else { 100. }))
                .h(px(400.)),
        );
    column()
        .child(if both {
            area.bar(ScrollBar::horizontal())
        } else {
            area
        })
        .into_any_element()
}

/// What keeps by itself where it stands: in every case another.
fn own_id(name: &'static str, state: &str) -> gpui_kit::SharedString {
    format!("{name} {state}").into()
}

/// Two parts of an accordion: one open, one closed.
fn accordion(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let one = |value, name, trigger, words, inside| {
        part(AccordionItem::new(value), name)
            .trigger(part(AccordionTrigger::new(), trigger).child(say(words)))
            .content(AccordionContent::new().child(say(inside)))
            .disabled(state == "disabled")
    };
    column()
        .child(
            part(Accordion::new("accordion"), "accordion")
                .default_value(["a"])
                .child(one("a", "first", "open", "open-text", "content-text"))
                .child(one("b", "second", "closed", "closed-text", "hidden-text")),
        )
        .into_any_element()
}

/// A code of four, in two groups.
fn input_otp(state: &str) -> AnyElement {
    let slot = |ix, name| part(InputOtpSlot::new(ix), name);
    column()
        .child(
            InputOtp::new(own_id("code", state))
                .max_length(4)
                .default_value(if state == "full-focus" { "1234" } else { "12" })
                .invalid(state.starts_with("invalid"))
                .disabled(state == "disabled")
                .child(
                    part(InputOtpGroup::new(), "group")
                        .child(slot(0, "first"))
                        .child(slot(1, "second")),
                )
                .child(part(InputOtpSeparator::new(), "separator"))
                .child(
                    part(InputOtpGroup::new(), "group-two")
                        .child(slot(2, "third"))
                        .child(slot(3, "fourth")),
                ),
        )
        .into_any_element()
}

fn item(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    if state.starts_with("link") {
        return column()
            .child(
                part(Item::new(), "rest")
                    .on_click("rest", |_, _, _| {})
                    .child(ItemContent::new().child(ItemTitle::new().child(say("rest-text")))),
            )
            .into_any_element();
    }
    let size = match state.rsplit('-').next() {
        Some("sm") => ItemSize::Sm,
        Some("xs") => ItemSize::Xs,
        _ => ItemSize::Default,
    };
    if state.starts_with("group") {
        return column()
            .child(
                part(ItemGroup::new(), "group")
                    .child(
                        part(Item::new(), "first")
                            .size(size)
                            .child(part(ItemMedia::new(), "media").child(say("media-text")))
                            .child(
                                ItemContent::new().child(ItemTitle::new().child(say("first-text"))),
                            ),
                    )
                    .child(part(ItemSeparator::new(), "separator"))
                    .child(
                        part(Item::new(), "second")
                            .size(size)
                            .variant(ItemVariant::Muted)
                            .child(
                                part(ItemHeader::new(), "header")
                                    .child(say("header-text"))
                                    .child(say("header-end-text")),
                            )
                            .child(ItemContent::new().child(say("second-text").into_any_element()))
                            .child(
                                part(ItemFooter::new(), "footer")
                                    .child(say("footer-text"))
                                    .child(say("footer-end-text")),
                            ),
                    ),
            )
            .into_any_element();
    }
    let media = part(ItemMedia::new(), "media");
    column()
        .child(
            part(Item::new(), "item")
                .size(size)
                .variant(ItemVariant::Outline)
                .child(if state.starts_with("image") {
                    media.variant(ItemMediaVariant::Image).image(picture())
                } else {
                    media.icon(IconName::File)
                })
                .child(
                    part(ItemContent::new(), "content")
                        .child(part(ItemTitle::new(), "title").child(say("title-text")))
                        .child(
                            part(ItemDescription::new(), "description")
                                .child(say("description-text")),
                        ),
                )
                .child(
                    part(ItemContent::new(), "beside").child(say("beside-text").into_any_element()),
                )
                .child(
                    part(ItemActions::new(), "actions")
                        .child(part(Button::new("button"), "button").child(say("button-text")))
                        .child(say("action-text")),
                ),
        )
        .into_any_element()
}

/// Its width is given: the letters of the browser and of a test's window are not as wide.
fn native_select(state: &str) -> AnyElement {
    let size = if state == "sm" {
        NativeSelectSize::Sm
    } else {
        NativeSelectSize::Default
    };
    column()
        .child(
            part(div(), "rest").w(px(120.)).child(
                NativeSelect::new("select")
                    .w_full()
                    .size(size)
                    .invalid(state == "invalid")
                    .disabled(state == "disabled")
                    .option(NativeSelectOption::new("one", "Words"))
                    .group(
                        NativeSelectOptGroup::new("Group")
                            .option(NativeSelectOption::new("two", "Other")),
                    ),
            ),
        )
        .into_any_element()
}

fn pagination(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    if !state.is_empty() {
        return column()
            .child(
                PaginationContent::new().child(
                    PaginationItem::new().child(
                        part(PaginationLink::new("rest"), "rest")
                            .active(state.starts_with("active"))
                            .child(say("rest-text")),
                    ),
                ),
            )
            .into_any_element();
    }
    let place = PaginationItem::new;
    column()
        .w(px(400.))
        .child(
            part(Pagination::new(), "pagination").child(
                part(PaginationContent::new(), "content")
                    .child(
                        place().child(
                            part(PaginationPrevious::new("previous"), "previous")
                                .text("")
                                .child(say("previous-text")),
                        ),
                    )
                    .child(
                        place().child(
                            part(PaginationLink::new("link"), "link").child(say("link-text")),
                        ),
                    )
                    .child(
                        place().child(
                            part(PaginationLink::new("active"), "active")
                                .active(true)
                                .child(say("active-text")),
                        ),
                    )
                    .child(place().child(part(PaginationEllipsis::new(), "ellipsis")))
                    .child(
                        place().child(
                            part(PaginationNext::new("next"), "next")
                                .text("")
                                .child(say("next-text")),
                        ),
                    ),
            ),
        )
        .into_any_element()
}

/// Two panels with a line between them, a quarter and three quarters of the room.
fn resizable(state: &str, ink: Ink) -> AnyElement {
    let panel = |part, name| {
        ResizablePanel::new()
            .default_size(relative(part))
            .child(Say { name, ink })
    };
    column()
        .child(
            div().w(px(281.)).h(px(121.)).child(
                part(ResizablePanelGroup::new(own_id("group", state)), "group")
                    .orientation(if state.starts_with("vertical") {
                        ResizableOrientation::Vertical
                    } else {
                        ResizableOrientation::Horizontal
                    })
                    .panel(panel(0.25, "first-text"))
                    .handle(
                        part(ResizableHandle::new(), "rest")
                            .with_handle(state.ends_with("handle") || state == "focus"),
                    )
                    .panel(panel(0.75, "second-text")),
            ),
        )
        .into_any_element()
}

fn slider(state: &str) -> AnyElement {
    let slider = part(Slider::new(own_id("slider", state)), "rest").disabled(state == "disabled");
    let slider = match state {
        "least" => slider.default_value(0.),
        "most" => slider.default_value(100.),
        "hover" => slider.default_value(50.),
        "range" | "vertical-range" => slider.default_value((20., 70.)),
        _ => slider.default_value(40.),
    };
    if state.starts_with("vertical") {
        let slider = slider.orientation(SliderOrientation::Vertical);
        return column()
            .child(div().h(px(200.)).flex().child(slider))
            .into_any_element();
    }
    column().child(slider).into_any_element()
}

fn toggle_group(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let has = |word| state.split('-').any(|other| other == word);
    // Under the pointer and with the focus none is pressed, and they stand against each other.
    let one = has("hover") || has("focus");
    let one_of = |value, name| part(ToggleGroupItem::new(value), name);
    column()
        .items_start()
        .child(
            part(ToggleGroup::new(own_id("group", state)), "group")
                .variant(if has("outline") {
                    ToggleVariant::Outline
                } else {
                    ToggleVariant::Default
                })
                .size(if has("sm") {
                    ToggleSize::Sm
                } else if has("lg") {
                    ToggleSize::Lg
                } else {
                    ToggleSize::Default
                })
                .orientation(if has("vertical") {
                    ToggleGroupOrientation::Vertical
                } else {
                    ToggleGroupOrientation::Horizontal
                })
                .spacing(if one || has("joined") { 0. } else { 2. })
                .disabled(has("disabled"))
                .default_value((!one).then_some("a"))
                .child(
                    one_of("a", if one { "rest" } else { "first" })
                        .icon_start(IconName::File)
                        .child(say("first-text")),
                )
                .child(one_of("b", "middle").child(say("middle-text")))
                .child(
                    one_of("c", "last")
                        .child(say("last-text"))
                        .icon_end(IconName::Copy),
                ),
        )
        .into_any_element()
}

/// The names of a bar. The bar itself says words, which are as wide as their letters: here it is
/// empty, and the names stand on it. `the_names_of_a_bar_stand_as_shadcns` has them in it.
fn menubar(state: &str, ink: Ink) -> AnyElement {
    let name = |name: &'static str, text: &'static str| {
        part(MenubarTrigger::new(name), name)
            .open(name == "open")
            .disabled(name == "disabled")
            .child(Say { name: text, ink })
    };
    div()
        .relative()
        .child(part(Menubar::new("bar"), "root").w(px(200.)))
        .child(
            div()
                .absolute()
                .left(px(4.))
                .top_0()
                .h_full()
                .flex()
                .items_center()
                .gap(glint_kit::tokens::rem(0.125))
                .child(name("rest", "rest-text"))
                .when(state == "names", |names| {
                    names
                        .child(name("open", "open-text"))
                        .child(name("disabled", "disabled-text"))
                }),
        )
        .into_any_element()
}

/// A page of 800 by 600, as the browser's window is, for what stands along its edges. What is
/// `left` and `top` on it stands in the corner of the case.
fn on_page(left: f32, top: f32, child: impl IntoElement) -> AnyElement {
    div()
        .relative()
        .size_0()
        .child(
            div()
                .absolute()
                .left(px(-left))
                .top(px(-top))
                .w(px(800.))
                .h(px(600.))
                .child(child),
        )
        .into_any_element()
}

fn sheet(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let (side, left, top) = match state {
        "left" => (SheetSide::Left, 0., 0.),
        "top" => (SheetSide::Top, 0., 0.),
        "bottom" => (SheetSide::Bottom, 0., 429.25),
        _ => (SheetSide::Right, 464., 0.),
    };
    on_page(
        left,
        top,
        part(SheetContent::new(), "content")
            .side(side)
            .child(
                part(SheetHeader::new(), "header")
                    .child(SheetTitle::new().child(say("title-text")))
                    .child(SheetDescription::new().child(say("description-text"))),
            )
            .child(say("body-text"))
            .child(
                part(SheetFooter::new(), "footer")
                    .child(part(Button::new("ok"), "ok").child(say("ok-text"))),
            ),
    )
}

fn drawer(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let handle = state.strip_prefix("handle-");
    let (direction, left, top) = match handle.unwrap_or(state) {
        "up" => (DrawerDirection::Up, 0., 0.),
        "left" => (DrawerDirection::Left, 0., 0.),
        "right" => (DrawerDirection::Right, 464., 0.),
        _ if handle.is_some() => (DrawerDirection::Down, 0., 474.75),
        _ => (DrawerDirection::Down, 0., 485.25),
    };
    on_page(
        left,
        top,
        part(DrawerContent::new(), "content")
            .swipe_direction(direction)
            .show_swipe_handle(handle.is_some())
            .child(
                part(DrawerHeader::new(), "header")
                    .child(DrawerTitle::new().child(say("title-text")))
                    .child(DrawerDescription::new().child(say("description-text"))),
            )
            .child(say("body-text"))
            .child(
                part(DrawerFooter::new(), "footer")
                    .child(part(Button::new("ok"), "ok").child(say("ok-text"))),
            ),
    )
}

fn navigation_menu(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let link = |name: &'static str, text: &'static str| {
        part(NavigationMenuLink::new(name), name).child(say(text))
    };
    if state == "open" {
        // The surface by itself; one that is open under its name is in `panels.rs`.
        return div()
            .flex()
            .child(
                part(NavigationMenuPositioner::new(), "content").child(
                    part(NavigationMenuContent::new(), "inside").child(
                        div()
                            .w(px(200.))
                            .child(
                                part(NavigationMenuLink::new("link"), "link")
                                    .child(Icon::new(IconName::Copy))
                                    .child(say("link-text")),
                            )
                            .child(link("active", "active-text").active(true)),
                    ),
                ),
            )
            .into_any_element();
    }
    let name = |name: &'static str, text: &'static str| {
        NavigationMenuItem::new(name).trigger(
            part(NavigationMenuTrigger::new(), name)
                .disabled(name == "disabled")
                .child(say(text)),
        )
    };
    let place = |name: &'static str, link| NavigationMenuItem::new(name).link(link);
    let list = NavigationMenuList::new().gap(px(12.));
    let list = match state {
        "links" => list
            .item(place("active", link("active", "active-text").active(true)))
            .item(place(
                "as-name",
                link("as-name", "as-name-text").trigger_style(),
            )),
        "link-hover" | "link-focus" => list.item(place("rest", link("rest", "rest-text"))),
        "" => list
            .item(name("rest", "rest-text"))
            .item(name("disabled", "disabled-text"))
            .item(place("link", link("link", "link-text"))),
        _ => list.item(name("rest", "rest-text")),
    };
    part(div(), "root")
        .w(px(300.))
        .h(px(200.))
        .child(NavigationMenu::new(own_id("navigation", state)).list(list))
        .into_any_element()
}

fn combobox(state: &str, ink: Ink) -> AnyElement {
    let say = move |name| Say { name, ink };
    match state {
        "open" | "open-highlighted" => {
            // The parts by themselves; a list that is open under its field is in `panels.rs`.
            let lit = state == "open-highlighted";
            part(ComboboxContent::new(), "content")
                .w(px(224.5))
                .child(
                    part(ComboboxList::new("list"), "list")
                        .child(
                            part(ComboboxGroup::new(), "group")
                                .child(part(ComboboxLabel::new(), "label").child(say("label-text")))
                                .child(
                                    part(ComboboxItem::new("one"), "item")
                                        .highlighted(lit)
                                        .child(say("item-text")),
                                )
                                .child(
                                    part(ComboboxItem::new("two"), "picked")
                                        .chosen(true)
                                        .child(Picture {
                                            name: "picked-icon",
                                            icon: IconName::Copy,
                                            ink,
                                        })
                                        .child(say("picked-text")),
                                ),
                        )
                        .child(part(ComboboxSeparator::new(), "separator"))
                        .child(
                            part(ComboboxGroup::new(), "second-group").child(
                                part(ComboboxItem::new("three"), "disabled")
                                    .disabled(true)
                                    .child(say("disabled-text")),
                            ),
                        ),
                )
                .into_any_element()
        }
        "empty" => {
            let draw = move |text: &gpui_kit::Entity<InputState>, _: &str| {
                part(ComboboxContent::new(), "content")
                    .w(px(224.5))
                    .child(
                        part(ComboboxInput::new(text), "group")
                            .show_trigger(false)
                            .in_content(true),
                    )
                    .child(part(ComboboxEmpty::new(), "empty").child(say("empty-text")))
                    .child(part(ComboboxList::new("list"), "list"))
                    .into_any_element()
            };
            Line(Box::new(draw), String::new()).into_any_element()
        }
        "button" => column()
            .child(ComboboxTrigger::new(
                part(Button::new("button"), "button")
                    .variant(ButtonVariant::Outline)
                    .child(ComboboxValue::new().child(say("button-text"))),
            ))
            .into_any_element(),
        "chips" | "no-chips" | "chips-invalid" | "chips-focus" => {
            let draw = move |text: &gpui_kit::Entity<InputState>, state: &str| {
                // What a chip says is as wide as its letters, so here it says nothing.
                let chip = |name: &'static str| {
                    part(ComboboxChip::new(name, ""), name).show_remove(name == "chip")
                };
                part(ComboboxChips::new(), "chips")
                    .w_full()
                    .when(matches!(state, "chips" | "chips-invalid"), |chips| {
                        chips.chip(chip("chip"))
                    })
                    .when(matches!(state, "chips" | "chips-focus"), |chips| {
                        chips.chip(chip("plain"))
                    })
                    .input(
                        part(ComboboxChipsInput::new(text), "typed")
                            .invalid(state == "chips-invalid"),
                    )
                    .into_any_element()
            };
            column()
                .child(Line(Box::new(draw), state.into()))
                .into_any_element()
        }
        _ => {
            let draw = move |text: &gpui_kit::Entity<InputState>, state: &str| {
                part(ComboboxInput::new(text), "rest")
                    .disabled(state == "disabled")
                    .invalid(state == "invalid")
                    .when(state == "clear", |field| field.on_clear(|_, _| {}))
                    .into_any_element()
            };
            column()
                .child(Line(Box::new(draw), state.into()))
                .into_any_element()
        }
    }
}

fn sonner(state: &str, ink: Ink, cx: &App) -> AnyElement {
    let say = |name| Say { name, ink };
    let kind = match state {
        "success" => Some(ToastType::Success),
        "info" => Some(ToastType::Info),
        "warning" => Some(ToastType::Warning),
        "error" => Some(ToastType::Error),
        "loading" => Some(ToastType::Loading),
        _ => None,
    };
    let whole = state == "success";
    let mut options = sonner::toast("Words");
    if let Some(kind) = kind {
        options = options.kind(kind);
    }
    let mut buttons = Vec::new();
    if whole {
        options = options.description("Words");
        buttons = vec![
            part(sonner::cancel("cancel", cx), "cancel")
                .child(say("cancel-text"))
                .into_any_element(),
            part(sonner::action("action", cx), "action")
                .child(say("action-text"))
                .into_any_element(),
        ];
    }
    part(SonnerToast::new("toast"), "content")
        .child(sonner::row(&options, buttons))
        .when(whole, |toast| {
            toast.child(part(sonner::close("close", cx), "close"))
        })
        .into_any_element()
}

/// Everything a sidebar holds.
fn sidebar_parts(sidebar: Sidebar, ink: Ink) -> Sidebar {
    let say = |name| Say { name, ink };
    let field = move |text: &gpui_kit::Entity<InputState>, _: &str| {
        SidebarInput::new(part(Input::new(text), "input")).into_any_element()
    };
    let rows = part(SidebarMenu::new(), "menu")
        .child(
            part(SidebarMenuItem::new(), "row")
                .button(
                    part(SidebarMenuButton::new("button"), "button")
                        .icon(IconName::File)
                        .child(say("button-text")),
                )
                .action(part(SidebarMenuAction::new("action"), "action").icon(IconName::Copy)),
        )
        .child(
            SidebarMenuItem::new()
                .button(
                    part(SidebarMenuButton::new("active"), "active")
                        .active(true)
                        .child(say("active-text")),
                )
                .badge(part(SidebarMenuBadge::new(), "badge").child(say("badge-text")))
                .child(
                    part(SidebarMenuSub::new(), "sub")
                        .child(
                            part(SidebarMenuSubItem::new(), "sub-row").child(
                                part(SidebarMenuSubButton::new("md"), "md")
                                    .icon(IconName::Info)
                                    .child(say("md-text")),
                            ),
                        )
                        .child(
                            SidebarMenuSubItem::new().child(
                                part(SidebarMenuSubButton::new("sm"), "sm")
                                    .size(SidebarMenuSubButtonSize::Sm)
                                    .active(true)
                                    .child(say("sm-text")),
                            ),
                        ),
                ),
        );
    sidebar
        .child(
            part(SidebarHeader::new(), "header").child(
                div()
                    .w_full()
                    .h(px(28.))
                    .child(Line(Box::new(field), String::new())),
            ),
        )
        .child(part(SidebarSeparator::new(), "separator"))
        .child(
            part(SidebarContent::new(), "scrolls").child(
                part(SidebarGroup::new(), "group")
                    .child(part(SidebarGroupLabel::new(), "label").child(say("label-text")))
                    .child(
                        part(SidebarGroupAction::new("group-action"), "group-action")
                            .icon(IconName::Search),
                    )
                    .child(part(SidebarGroupContent::new(), "group-content").child(rows)),
            ),
        )
        .child(part(SidebarFooter::new(), "footer").child(say("footer-text")))
}

fn sidebar(state: &str, ink: Ink) -> AnyElement {
    let id = own_id("sidebar", state);
    match state {
        "rows" | "row-hover" | "outline-hover" | "row-focus" | "skeleton" => {
            return sidebar_rows(state, ink);
        }
        _ => {}
    }
    let right = state == "right";
    let closed = state.ends_with("icons") || state.ends_with("closed");
    let sidebar = Sidebar::new(id)
        .side(if right {
            SidebarSide::Right
        } else {
            SidebarSide::Left
        })
        .variant(match state {
            "floating" | "floating-icons" => SidebarVariant::Floating,
            "inset" | "inset-closed" => SidebarVariant::Inset,
            _ => SidebarVariant::Sidebar,
        })
        .collapsible(if state.ends_with("icons") {
            SidebarCollapsible::Icon
        } else {
            SidebarCollapsible::Offcanvas
        });
    let sidebar = if state == "inset-closed" {
        sidebar
    } else {
        sidebar_parts(sidebar, ink)
    };
    let page = part(SidebarInset::new(), "page").child(
        div()
            .flex()
            .child(part(div(), "toggle").child(SidebarTrigger::new("toggle"))),
    );
    let provider = part(
        SidebarProvider::new(own_id("sidebar-provider", state)),
        "root",
    )
    .open(!closed);
    on_page(
        0.,
        0.,
        if right {
            provider.child(page).sidebar(sidebar)
        } else {
            provider.sidebar(sidebar).child(page)
        },
    )
}

/// Rows alone, in a sidebar that never closes.
fn sidebar_rows(state: &str, ink: Ink) -> AnyElement {
    let say = |name| Say { name, ink };
    let row = |name: &'static str, text: &'static str| {
        part(SidebarMenuButton::new(name), name).child(say(text))
    };
    let menu = part(SidebarMenu::new(), "menu");
    let menu = match state {
        "rows" => menu
            .child(
                SidebarMenuItem::new()
                    .button(row("small", "small-text").size(SidebarMenuButtonSize::Sm))
                    .action(
                        part(SidebarMenuAction::new("small-action"), "small-action")
                            .icon(IconName::Copy),
                    ),
            )
            .child(
                SidebarMenuItem::new()
                    .button(row("large", "large-text").size(SidebarMenuButtonSize::Lg))
                    .badge(
                        part(SidebarMenuBadge::new(), "large-badge").child(say("large-badge-text")),
                    ),
            )
            .child(
                SidebarMenuItem::new().button(
                    row("outline", "outline-text").variant(SidebarMenuButtonVariant::Outline),
                ),
            )
            .child(SidebarMenuItem::new().button(row("disabled", "disabled-text").disabled(true))),
        "skeleton" => menu.child(
            part(SidebarMenuSkeleton::new("line"), "line")
                .show_icon(true)
                .width(0.7),
        ),
        _ => menu.child(SidebarMenuItem::new().button(
            row("rest", "rest-text").when(state == "outline-hover", |row| {
                row.variant(SidebarMenuButtonVariant::Outline)
            }),
        )),
    };
    part(
        SidebarProvider::new(own_id("sidebar-provider", state)),
        "root",
    )
    .w(px(240.))
    .h_auto()
    .child(
        part(Sidebar::new(own_id("sidebar", state)), "sidebar")
            .collapsible(SidebarCollapsible::None)
            .child(part(SidebarGroup::new(), "group").child(menu)),
    )
    .into_any_element()
}

/// What a day says: 10 px wide, where a [`Say`] would not fit.
#[derive(IntoElement)]
struct Small(String, Ink);

impl RenderOnce for Small {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let rem = window.rem_size();
        let size = style.font_size.to_pixels(rem);
        let line = style.line_height.to_pixels(style.font_size, rem);
        let set = text_name(&self.0, size.as_f32(), line.as_f32(), style.font_weight.0);
        let words = div()
            .debug_selector(move || self.0)
            .flex_none()
            .mx_auto()
            .w(px(10.))
            .h(line);
        match self.1 {
            Ink::Shown => words.flex().justify_center().child("1"),
            Ink::Boxes => words.child(div().debug_selector(|| set).size_full().child(ink_box())),
        }
    }
}

/// A [`Say`] with a name that is made as it is drawn.
#[derive(IntoElement)]
struct Named40(String, Ink);

impl RenderOnce for Named40 {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self(name, ink) = self;
        // A test's names live as long as it does.
        Say {
            name: name.leak(),
            ink,
        }
    }
}

/// The day of January 2026.
pub fn january(day: i8) -> Date {
    date(2026, 1, day)
}

fn calendar(state: &str, ink: Ink) -> AnyElement {
    // Its words are the original's boxes in a comparison, and its own in a picture.
    let base = part(Calendar::new(own_id("calendar", state)), "root")
        .default_month(january(1))
        .today(january(14));
    let base = if ink == Ink::Shown {
        base
    } else {
        base.format_caption(move |month| Named40(format!("caption-text {month}"), ink))
            .format_weekday(move |day| {
                let monday = day == Weekday::Monday;
                Small(if monday { "weekday-text" } else { "weekday" }.into(), ink)
            })
            .format_day(move |day| Small(format!("day-text {day}"), ink))
            .format_week(move |week| {
                Small(if week == 2 { "week-text" } else { "week" }.into(), ink)
            })
            .format_month(move |_| Named40("month-text".into(), ink))
            .format_year(move |_| Named40("year-text".into(), ink))
    };
    let february = date(2026, 2, 3);
    let calendar = match state {
        "today" => base
            .selected(january(17))
            .today(january(17))
            .start_month(january(1))
            .end_month(january(31))
            .fixed_weeks(true),
        "keyboard" => base.selected(january(20)).auto_focus(true),
        "multiple" => base.selected(vec![january(6), january(7)]),
        "range" | "range-hover" => base.selected(CalendarRange::new(january(9), january(20))),
        "range-one" => base.selected(CalendarRange::new(january(9), january(9))),
        "range-today" => base.selected(CalendarRange::new(january(14), january(16))),
        "range-off" => base.selected(CalendarRange::new(january(27), february)),
        "two" => base
            .number_of_months(2)
            .selected(CalendarRange::new(january(27), february)),
        "weeks" => base.show_week_number(true).selected(january(4)),
        "dropdown" => base
            .caption_layout(CalendarCaption::Dropdown)
            .selected(january(20)),
        "cells" => base.cell_size(px(38.5)).selected(january(20)),
        "hover" | "selected-hover" => base.selected(january(20)),
        _ => base
            .selected(january(20))
            .disabled(CalendarMatcher::Day(january(6))),
    };
    div().flex().child(calendar).into_any_element()
}

fn carousel(state: &str, ink: Ink) -> AnyElement {
    let vertical = state == "vertical";
    let slides = [
        ("one", "one-text"),
        ("two", "two-text"),
        ("three", "three-text"),
    ];
    let slides = slides.map(|(name, text)| {
        let slide = part(CarouselItem::new(), name).child(Say { name: text, ink });
        if state == "half" {
            slide.basis(0.5)
        } else {
            slide
        }
    });
    let content = part(CarouselContent::new(), "content-row").children(slides);
    let carousel = part(Carousel::new(own_id("carousel", state)), "root")
        .orientation(if vertical {
            CarouselOrientation::Vertical
        } else {
            CarouselOrientation::Horizontal
        })
        .options(CarouselOptions {
            align: CarouselAlign::Start,
            ..CarouselOptions::default()
        })
        .w(px(200.))
        .m(px(60.))
        .child(if vertical {
            content.h(px(100.))
        } else {
            content
        })
        .child(part(CarouselPrevious::new(), "previous"))
        .child(part(CarouselNext::new(), "next"));
    div().flex().child(carousel).into_any_element()
}
