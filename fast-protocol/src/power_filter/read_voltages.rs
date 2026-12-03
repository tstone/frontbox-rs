use crate::*;

/// Volts per count of the raw reading. Each input has a 158K / 4.02K divider, read by a 10-bit ADC against a 1.5V
/// reference, accumulating 16 samples.
const VOLTS_PER_COUNT: f32 = 0.003690;

/// Read the voltage of each of the power filter board's outputs (IV), e.g. `IV:3330,339D,0CD1,0CD3,0CE4,0CB5`
#[derive(Debug, Clone)]
pub struct ReadVoltagesCommand;

impl FastStringDispatch for ReadVoltagesCommand {
  fn to_string(&self) -> String {
    "IV:\r".into()
  }
}

impl FastQuery for ReadVoltagesCommand {
  type Response = PowerVoltages;

  fn prefix(&self) -> &'static str {
    "iv"
  }

  fn parse(&self, raw: RawResponse) -> Result<Self::Response, FastResponseError> {
    // raw ADC counts in hex; FAST plans for the board to send volts instead
    let counts = raw
      .payload
      .split(',')
      .map(|count| u16::from_str_radix(count.trim(), 16))
      .collect::<Result<Vec<u16>, _>>()
      .map_err(|_| FastResponseError::InvalidFormat)?;
    let counts: [u16; 6] = counts
      .try_into()
      .map_err(|_| FastResponseError::InvalidFormat)?;
    Ok(PowerVoltages {
      volts: counts.map(|count| count as f32 * VOLTS_PER_COUNT),
    })
  }
}

/// The voltage of each of a power filter board's outputs
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PowerVoltages {
  /// In the order of [`PowerOutput::ALL`]
  pub volts: [f32; 6],
}

impl PowerVoltages {
  pub fn get(&self, output: PowerOutput) -> f32 {
    self.volts[output.index()]
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parse(payload: &str) -> Result<PowerVoltages, FastResponseError> {
    ReadVoltagesCommand.parse(RawResponse {
      prefix: "IV".into(),
      payload: payload.into(),
      ..Default::default()
    })
  }

  #[test]
  fn converts_counts_to_volts() {
    let voltages = parse("3330,339D,0CD1,0CD3,0CE4,0CB5").unwrap();
    // the readings FAST worked out from the same report
    let expected = [48.35, 48.76, 12.11, 12.11, 12.18, 12.00];
    for (output, volts) in PowerOutput::ALL.into_iter().zip(expected) {
      assert!(
        (voltages.get(output) - volts).abs() < 0.01,
        "{output:?} read {}, expected {volts}",
        voltages.get(output)
      );
    }
  }

  #[test]
  fn rejects_the_wrong_number_of_outputs() {
    assert_eq!(parse("3330,339D"), Err(FastResponseError::InvalidFormat));
  }

  #[test]
  fn rejects_a_failure() {
    assert_eq!(parse("F"), Err(FastResponseError::InvalidFormat));
  }
}
