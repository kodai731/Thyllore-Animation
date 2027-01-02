use thyllore_history_core::HeldMemory;

/// State on the device that follows an input: the input the device holds, and the one it refused.
/// The device is asked for a needed input that is neither; nothing else marks an input applied.
#[derive(Clone, Debug, Default, HeldMemory)]
pub struct DeviceFollowed<Input> {
    applied: Input,
    refused: Option<Input>,
}

impl<Input: PartialEq> DeviceFollowed<Input> {
    pub fn applied(&self) -> &Input {
        &self.applied
    }

    pub fn holds_refusal(&self) -> bool {
        self.refused.is_some()
    }

    /// Whether the device is asked for `needed`. A refusal is dropped once the applied input is needed
    /// again, so returning to the refused input asks the device again.
    pub fn owes(&mut self, needed: &Input) -> bool {
        if *needed == self.applied {
            self.refused = None;
            return false;
        }

        self.refused.as_ref() != Some(needed)
    }

    /// Takes what the device answered when it was asked for `needed`.
    pub fn settle<T, E>(&mut self, needed: Input, outcome: &Result<T, E>) {
        match outcome {
            Ok(_) => {
                self.applied = needed;
                self.refused = None;
            }
            Err(_) => self.refuse(needed),
        }
    }

    /// The device could not be asked for `needed`, which counts as its refusal.
    pub fn refuse(&mut self, needed: Input) {
        self.refused = Some(needed);
    }
}

#[cfg(test)]
mod tests {
    use super::DeviceFollowed;

    const TAKEN: Result<(), ()> = Ok(());
    const REFUSED: Result<(), ()> = Err(());

    #[test]
    fn an_input_the_device_holds_is_not_owed() {
        let mut followed = DeviceFollowed::<u32>::default();
        let owed_before_the_device_took_it = followed.owes(&7);

        followed.settle(7, &TAKEN);

        assert!(owed_before_the_device_took_it);
        assert!(!followed.owes(&7));
        assert_eq!(*followed.applied(), 7);
    }

    #[test]
    fn a_refused_input_is_not_owed_until_another_is_needed() {
        let mut followed = DeviceFollowed::<u32>::default();

        followed.settle(7, &REFUSED);

        assert!(!followed.owes(&7));
        assert!(followed.owes(&8));
        assert_eq!(*followed.applied(), 0);
    }

    #[test]
    fn a_refused_input_is_owed_again_once_the_applied_input_was_needed_in_between() {
        let mut followed = DeviceFollowed::<u32>::default();
        followed.settle(7, &REFUSED);

        let owed_when_the_applied_input_is_needed = followed.owes(&0);

        assert!(!owed_when_the_applied_input_is_needed);
        assert!(!followed.holds_refusal());
        assert!(followed.owes(&7));
    }

    #[test]
    fn an_input_the_device_takes_ends_the_refusal_of_another() {
        let mut followed = DeviceFollowed::<u32>::default();
        followed.settle(7, &REFUSED);

        followed.settle(8, &TAKEN);

        assert!(!followed.holds_refusal());
        assert!(followed.owes(&7));
    }
}
