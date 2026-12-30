//! The agenda: open todos due today or overdue, as the daily digest sends it.

use std::cmp::Reverse;

use chrono::NaiveDate;
use todo_client::{Place, Priority, Todo};

/// Open todos due today or before.
#[derive(Debug)]
pub(super) struct Agenda {
    /// How many are overdue.
    pub(super) overdue: usize,
    /// How many are due today.
    pub(super) today: usize,
    /// One line per todo, overdue first (oldest first), then today's; higher
    /// priority first.
    pub(super) text: String,
}

/// One todo of the agenda.
#[derive(Debug)]
struct AgendaTodo {
    /// What to do.
    text: String,
    /// Due date.
    due: NaiveDate,
    /// `true` if due before today.
    overdue: bool,
    /// Priority.
    priority: Priority,
}

impl Agenda {
    /// Keeps the open todos due on or before `today`.
    pub(super) fn build(todos: Vec<(Place, Todo)>, today: NaiveDate) -> Self {
        let mut todos: Vec<AgendaTodo> = todos
            .into_iter()
            .filter(|(_, todo)| !todo.status.is_closed())
            .filter_map(|(_, todo)| {
                let due = todo.due.filter(|due| *due <= today)?;
                Some(AgendaTodo {
                    overdue: todo.is_overdue(today),
                    text: todo.text,
                    due,
                    priority: todo.priority,
                })
            })
            .collect();
        todos.sort_by_key(|todo| (todo.due, Reverse(todo.priority)));
        let overdue = todos.iter().filter(|todo| todo.overdue).count();
        let text = if todos.is_empty() {
            "Nothing due".to_owned()
        } else {
            todos
                .iter()
                .map(|todo| todo.line(today))
                .collect::<Vec<_>>()
                .join("\n")
        };
        Self {
            overdue,
            today: todos.len() - overdue,
            text,
        }
    }
}

impl AgendaTodo {
    /// `• text`, or `⚠ text (3d late)` when overdue.
    fn line(&self, today: NaiveDate) -> String {
        if self.overdue {
            let late = (today - self.due).num_days();
            format!("⚠ {} ({late}d late)", self.text)
        } else {
            format!("• {}", self.text)
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::server::{test_app, todos::today};

    /// The agenda of a store holding `md`.
    fn agenda_of(md: &str) -> Agenda {
        let (state, _app) = test_app(md);
        Agenda::build(state.list_todos(None, None).expect("todos"), today())
    }

    /// A topic with todos due around `today()`.
    fn topic() -> String {
        let day = |offset: i64| today() + chrono::Duration::days(offset);
        format!(
            "- [ ] later 📅 {} ^aaaaaa\n\
            - [ ] today low 🔽 📅 {} ^bbbbbb\n\
            - [ ] today high ⏫ 📅 {} ^cccccc\n\
            - [/] late 📅 {} ^dddddd\n\
            - [x] late but done 📅 {} ✅ {} ^eeeeee\n\
            - [-] late but cancelled 📅 {} ^ffffff\n\
            - [ ] no date ^gggggg\n",
            day(1),
            day(0),
            day(0),
            day(-3),
            day(-3),
            day(0),
            day(-3),
        )
    }

    #[test]
    fn lists_overdue_then_today() {
        let agenda = agenda_of(&topic());
        assert_eq!((agenda.overdue, agenda.today), (1, 2));
        assert_eq!(agenda.text, "⚠ late (3d late)\n• today high\n• today low");
    }

    #[test]
    fn nothing_due_says_so() {
        let agenda = agenda_of("- [ ] no date ^aaaaaa\n");
        assert_eq!((agenda.overdue, agenda.today), (0, 0));
        assert_eq!(agenda.text, "Nothing due");
    }
}
