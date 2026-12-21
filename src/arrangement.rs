use crate::{Display, Message};
use cosmic::iced::{Event, Point, Rectangle, Size, mouse};
use cosmic::widget::canvas::{self, Action};

pub struct Arrangement<'a> {
    pub displays: &'a [Display],
    pub selected: usize,
    pub enabled: bool,
}

#[derive(Default)]
pub struct State {
    drag: Option<Drag>,
}

struct Drag {
    index: usize,
    start: Point,
    origin: Point,
    preview: Point,
    moved: bool,
}

#[derive(Clone, Copy, Debug)]
struct Region {
    index: usize,
    rect: Rectangle,
}

fn regions(displays: &[Display]) -> Vec<Region> {
    displays
        .iter()
        .enumerate()
        .filter_map(|(index, display)| {
            let mode = display.current.as_ref()?;
            if !display.enabled || !display.scale.is_finite() || display.scale <= 0.0 {
                return None;
            }
            let (width, height) = if display.transform % 2 == 1 {
                (mode.height, mode.width)
            } else {
                (mode.width, mode.height)
            };
            Some(Region {
                index,
                rect: Rectangle {
                    x: display.x as f32,
                    y: display.y as f32,
                    width: (width as f64 / display.scale).floor().max(1.0) as f32,
                    height: (height as f64 / display.scale).floor().max(1.0) as f32,
                },
            })
        })
        .collect()
}

struct Projection {
    origin: Point,
    factor: f32,
}

impl Projection {
    fn new(regions: &[Region], size: Size) -> Option<Self> {
        let first = regions.first()?.rect;
        let (mut left, mut top, mut right, mut bottom) = (
            first.x,
            first.y,
            first.x + first.width,
            first.y + first.height,
        );
        for region in &regions[1..] {
            left = left.min(region.rect.x);
            top = top.min(region.rect.y);
            right = right.max(region.rect.x + region.rect.width);
            bottom = bottom.max(region.rect.y + region.rect.height);
        }
        let factor = ((size.width - 40.0).max(1.0) / (right - left).max(1.0))
            .min((size.height - 40.0).max(1.0) / (bottom - top).max(1.0));
        Some(Self {
            origin: Point::new(
                (size.width - (right - left) * factor) / 2.0 - left * factor,
                (size.height - (bottom - top) * factor) / 2.0 - top * factor,
            ),
            factor,
        })
    }

    fn rect(&self, rect: Rectangle) -> Rectangle {
        Rectangle {
            x: self.origin.x + rect.x * self.factor,
            y: self.origin.y + rect.y * self.factor,
            width: rect.width * self.factor,
            height: rect.height * self.factor,
        }
    }
}

fn snapped_position(
    regions: &[Region],
    index: usize,
    wanted: Point,
    threshold: f32,
) -> Option<Point> {
    let moving = regions.iter().find(|region| region.index == index)?.rect;
    let mut best: Option<(f32, Point)> = None;
    for other in regions.iter().filter(|region| region.index != index) {
        let rect = other.rect;
        let align = |value: f32, start: f32, end: f32| {
            [start, end]
                .into_iter()
                .min_by(|a, b| (a - value).abs().total_cmp(&(b - value).abs()))
                .filter(|edge| (edge - value).abs() <= threshold)
                .unwrap_or(value)
        };
        let x = align(wanted.x, rect.x, rect.x + rect.width - moving.width);
        let y = align(wanted.y, rect.y, rect.y + rect.height - moving.height);
        let candidates = [
            Point::new(
                rect.x - moving.width,
                y.clamp(rect.y - moving.height + 1.0, rect.y + rect.height - 1.0),
            ),
            Point::new(
                rect.x + rect.width,
                y.clamp(rect.y - moving.height + 1.0, rect.y + rect.height - 1.0),
            ),
            Point::new(
                x.clamp(rect.x - moving.width + 1.0, rect.x + rect.width - 1.0),
                rect.y - moving.height,
            ),
            Point::new(
                x.clamp(rect.x - moving.width + 1.0, rect.x + rect.width - 1.0),
                rect.y + rect.height,
            ),
        ];
        for point in candidates {
            let candidate = Rectangle {
                x: point.x,
                y: point.y,
                ..moving
            };
            if regions
                .iter()
                .any(|region| region.index != index && overlaps(candidate, region.rect))
            {
                continue;
            }
            let distance = (point.x - wanted.x).powi(2) + (point.y - wanted.y).powi(2);
            if best.is_none_or(|(best_distance, _)| distance < best_distance) {
                best = Some((distance, point));
            }
        }
    }
    best.map(|(_, point)| point)
}

fn overlaps(a: Rectangle, b: Rectangle) -> bool {
    a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
}

impl canvas::Program<Message, cosmic::Theme, cosmic::Renderer> for Arrangement<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let regions = regions(self.displays);
        let projection = Projection::new(&regions, bounds.size())?;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if self.enabled => {
                let position = cursor.position_in(bounds)?;
                let region = regions
                    .iter()
                    .rev()
                    .find(|region| projection.rect(region.rect).contains(position))?;
                state.drag = Some(Drag {
                    index: region.index,
                    start: position,
                    origin: Point::new(region.rect.x, region.rect.y),
                    preview: Point::new(region.rect.x, region.rect.y),
                    moved: false,
                });
                Some(Action::capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { position, .. }) => {
                let drag = state.drag.as_mut()?;
                let position = Point::new(position.x - bounds.x, position.y - bounds.y);
                let delta = position - drag.start;
                drag.moved |= delta.x.abs().max(delta.y.abs()) >= 4.0;
                if self.displays.get(drag.index)?.mirror.is_none() {
                    let wanted = Point::new(
                        drag.origin.x + delta.x / projection.factor,
                        drag.origin.y + delta.y / projection.factor,
                    );
                    let independent: Vec<_> = regions
                        .iter()
                        .copied()
                        .filter(|region| self.displays[region.index].mirror.is_none())
                        .collect();
                    if let Some(position) =
                        snapped_position(&independent, drag.index, wanted, 8.0 / projection.factor)
                    {
                        drag.preview = position;
                    }
                }
                Some(Action::request_redraw().and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let drag = state.drag.take()?;
                let message = if drag.moved && self.displays.get(drag.index)?.mirror.is_none() {
                    Message::Position(
                        drag.index,
                        drag.preview.x.round() as i32,
                        drag.preview.y.round() as i32,
                    )
                } else {
                    Message::Display(drag.index)
                };
                Some(Action::publish(message).and_capture())
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &cosmic::Renderer,
        _theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry<cosmic::Renderer>> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let regions = regions(self.displays);
        if let Some(projection) = Projection::new(&regions, bounds.size()) {
            let theme = cosmic::theme::active();
            let colors = theme.cosmic();
            for region in &regions {
                let mut rect = region.rect;
                if let Some(drag) = &state.drag
                    && drag.index == region.index
                {
                    rect.x = drag.preview.x;
                    rect.y = drag.preview.y;
                }
                let rect = projection.rect(rect);
                let background = if region.index == self.selected {
                    colors.accent_color()
                } else {
                    colors.palette.neutral_4
                };
                let path = canvas::Path::rounded_rectangle(
                    Point::new(rect.x, rect.y),
                    rect.size(),
                    4.0.into(),
                );
                frame.fill(&path, cosmic::iced::Color::from(background));
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_width(2.0)
                        .with_color(colors.palette.neutral_7.into()),
                );
                let badge = canvas::Path::circle(
                    rect.center(),
                    (rect.width.min(rect.height) / 4.0).clamp(7.0, 15.0),
                );
                frame.fill(&badge, cosmic::iced::Color::from(colors.palette.neutral_1));
                frame.fill_text(canvas::Text {
                    content: (region.index + 1).to_string(),
                    position: rect.center(),
                    color: colors.palette.neutral_10.into(),
                    size: 16.0.into(),
                    align_x: cosmic::iced::alignment::Horizontal::Center.into(),
                    align_y: cosmic::iced::alignment::Vertical::Center,
                    ..Default::default()
                });
            }
        }
        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drag.is_some() {
            return mouse::Interaction::Grabbing;
        }
        let regions = regions(self.displays);
        if self.enabled
            && cursor.position_in(bounds).is_some_and(|position| {
                Projection::new(&regions, bounds.size()).is_some_and(|projection| {
                    regions
                        .iter()
                        .any(|region| projection.rect(region.rect).contains(position))
                })
            })
        {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Mode;
    use cosmic::widget::canvas::Program;

    fn display(name: &str, x: i32) -> Display {
        let mode = Mode {
            width: 1920,
            height: 1080,
            refresh: 60000,
        };
        Display {
            name: name.into(),
            description: name.into(),
            enabled: true,
            mirror: None,
            modes: vec![mode.clone()],
            current: Some(mode),
            scale: 1.0,
            x,
            y: 0,
            transform: 0,
            vrr: None,
            vrr_supported: false,
        }
    }

    #[test]
    fn geometry_uses_logical_size_and_orientation() {
        let mut rotated = display("DP-1", -1200);
        rotated.scale = 1.5;
        rotated.transform = 1;
        let regions = regions(&[rotated]);
        assert_eq!(
            regions[0].rect,
            Rectangle {
                x: -1200.0,
                y: 0.0,
                width: 720.0,
                height: 1280.0
            }
        );
    }

    #[test]
    fn dragging_a_display_publishes_snapped_position() {
        let displays = [display("DP-1", 0), display("DP-2", 1920)];
        let arrangement = Arrangement {
            displays: &displays,
            selected: 0,
            enabled: true,
        };
        let bounds = Rectangle {
            x: 10.0,
            y: 20.0,
            width: 260.0,
            height: 160.0,
        };
        let projection = Projection::new(&regions(&displays), bounds.size()).unwrap();
        let start = projection.rect(regions(&displays)[1].rect).center()
            + cosmic::iced::Vector::new(bounds.x, bounds.y);
        let destination = Point::new(start.x - 3840.0 * projection.factor, start.y);
        let mut state = State::default();
        arrangement
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(start),
            )
            .unwrap();
        arrangement
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: destination,
                }),
                bounds,
                mouse::Cursor::Available(destination),
            )
            .unwrap();
        let action = arrangement
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(destination),
            )
            .unwrap();
        assert!(matches!(
            action.into_inner().0,
            Some(Message::Position(1, -1920, 0))
        ));
    }

    #[test]
    fn snaps_to_nearest_free_edge_without_overlapping() {
        let regions = [
            Region {
                index: 0,
                rect: Rectangle {
                    x: 0.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
            },
            Region {
                index: 1,
                rect: Rectangle {
                    x: 100.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
            },
            Region {
                index: 2,
                rect: Rectangle {
                    x: -100.0,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                },
            },
        ];
        let position = snapped_position(&regions, 1, Point::new(-95.0, 0.0), 8.0).unwrap();
        let moved = Rectangle {
            x: position.x,
            y: position.y,
            ..regions[1].rect
        };
        assert!(
            regions
                .iter()
                .filter(|region| region.index != 1)
                .all(|region| !overlaps(moved, region.rect))
        );
        assert_ne!(position, Point::new(-100.0, 0.0));
    }
}
