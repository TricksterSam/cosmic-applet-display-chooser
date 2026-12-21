use cosmic::app::{Core, Task};
use cosmic::iced::{Length, Size, window};
use cosmic::widget::{self, container};
use cosmic::{Application, Element};

struct Confirmation {
    core: Core,
}

#[derive(Clone, Debug)]
enum Message {
    Keep,
    Revert,
}

impl Application for Confirmation {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "io.github.trickstersam.CosmicDisplayChooser.Confirm";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(mut core: Core, _: ()) -> (Self, Task<Message>) {
        core.window.show_headerbar = false;
        (Self { core }, Task::none())
    }

    fn on_close_requested(&self, _: window::Id) -> Option<Message> {
        Some(Message::Revert)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Keep => std::process::exit(0),
            Message::Revert => std::process::exit(2),
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let dialog: Element<_> = widget::dialog()
            .is_overlay(false)
            .title("Keep display settings?")
            .body("The previous display settings will be restored automatically unless you keep these changes.")
            .primary_action(widget::button::suggested("Keep changes").on_press(Message::Keep))
            .secondary_action(widget::button::standard("Revert settings").on_press(Message::Revert))
            .into();
        container(dialog).center(Length::Fill).into()
    }
}

pub fn run() -> cosmic::iced::Result {
    let settings = cosmic::app::Settings::default()
        .size(Size::new(380.0, 220.0))
        .exit_on_close(false)
        .is_daemon(false);
    cosmic::app::run::<Confirmation>(settings, ())
}
