// Pinned VersionedXcm bodies shared by the Rococo sender and DEOS destination tests.
// Funded XcmPallet::execute with a separate remote execution fee and principal.
pub(crate) const RELAY_SPLIT_PAYLOAD: &[u8] = &[
  5, 24, 1, 4, 1, 0, 0, 7, 0, 228, 11, 84, 2, 48, 1, 0, 0, 7, 0, 228, 11, 84, 2, 1, 4, 1, 0, 0, 11,
  0, 48, 239, 125, 186, 2, 10, 13, 1, 2, 4, 0, 1, 1, 0, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9,
  9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 44, 176, 65, 95, 111, 71, 121, 95, 112, 40,
  192, 24, 23, 5, 164, 230, 64, 108, 161, 229, 177, 182, 118, 176, 113, 160, 8, 75, 136, 123, 32,
  117, 18,
];

// Raw Rococo router delivery of the same split without a supplied topic.
pub(crate) const ROUTER_SPLIT_TOPIC: [u8; 32] = [
  43, 216, 143, 153, 241, 233, 208, 215, 185, 255, 107, 134, 153, 69, 68, 66, 45, 71, 103, 1, 184,
  96, 86, 137, 38, 8, 72, 237, 224, 121, 21, 55,
];

// Bare Parent retry queued by ParasSudoWrapper::sudo_queue_downward_xcm.
pub(crate) const ROOT_FEE_RETRY_PAYLOAD: &[u8] = &[
  5, 16, 47, 0, 1, 1, 0, 24, 4, 1, 0, 0, 7, 0, 228, 11, 84, 2, 0, 0, 13, 1, 2, 4, 0, 1, 1, 0, 9, 9,
  9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 44, 42,
  42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42, 42,
  42, 42, 42, 42, 42, 42, 42,
];
