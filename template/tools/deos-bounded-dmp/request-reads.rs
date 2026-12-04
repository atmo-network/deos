//! Test-only observer for one SDK `state` Get or Append key. Never call back into externalities.
use std::{
  fmt,
  sync::{Arc, Mutex},
};
use tracing::{
  field::{Field, Visit},
  Event, Subscriber,
};
use tracing_subscriber::{filter, layer::Context, prelude::*, Layer};

#[derive(Default)]
struct Get {
  method: String,
  key: String,
  encoded: String,
}
impl Visit for Get {
  fn record_str(&mut self, field: &Field, value: &str) {
    if field.name() == "method" {
      self.method = value.to_owned();
    }
  }
  fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
    match field.name() {
      "key" => self.key = format!("{value:?}"),
      "value" | "result_encoded" => self.encoded = format!("{value:?}"),
      _ => {}
    }
  }
}
struct Reads {
  method: &'static str,
  key: String,
  values: Arc<Mutex<Vec<Vec<u8>>>>,
}
impl<S: Subscriber> Layer<S> for Reads {
  fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
    let mut get = Get::default();
    event.record(&mut get);
    if get.method == self.method && get.key == self.key {
      self
        .values
        .lock()
        .unwrap()
        .push(hex::decode(get.encoded).unwrap());
    }
  }
}
pub(super) fn observe<T>(key: &[u8], run: impl FnOnce() -> T) -> (T, Vec<Vec<u8>>) {
  collect(key, "Get", "result_encoded", run)
}
pub(super) fn appends<T>(key: &[u8], run: impl FnOnce() -> T) -> (T, Vec<Vec<u8>>) {
  collect(key, "Append", "value", run)
}
fn collect<T>(
  key: &[u8],
  method: &'static str,
  field: &'static str,
  run: impl FnOnce() -> T,
) -> (T, Vec<Vec<u8>>) {
  let values = Arc::new(Mutex::new(Vec::new()));
  let layer = Reads {
    method,
    key: hex::encode(key),
    values: values.clone(),
  };
  let subscriber =
    tracing_subscriber::registry().with(layer.with_filter(filter::filter_fn(move |m| {
      m.target() == "state" && m.fields().field(field).is_some()
    })));
  let out = tracing::subscriber::with_default(subscriber, run);
  let rows = Arc::try_unwrap(values).unwrap().into_inner().unwrap();
  (out, rows)
}
