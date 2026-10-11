//! Domain ID newtypes.
//!
//! Using newtype wrappers over UUID prevents accidentally passing a `ClipId` where a
//! `StreamId` is expected. The compiler catches this class of bug at compile time.
//!
//! All ID types serialize/deserialize as plain UUID strings in JSON.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_newtype {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Generate a new random ID.
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Access the inner UUID value.
            pub fn inner(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl From<Uuid> for $name {
            fn from(id: Uuid) -> Self {
                Self(id)
            }
        }
    };
}

uuid_newtype!(OrganizationId, "Identifies a tenant organization.");
uuid_newtype!(UserId, "Identifies a user account.");
uuid_newtype!(StreamId, "Identifies a live stream.");
uuid_newtype!(RecordingId, "Identifies a recording session.");
uuid_newtype!(AssetId, "Identifies a media asset.");
uuid_newtype!(ClipId, "Identifies a clip.");
uuid_newtype!(ClipVersionId, "Identifies a specific version of a clip.");
uuid_newtype!(DestinationId, "Identifies a publishing destination.");
uuid_newtype!(JobId, "Identifies a processing or publishing job.");
uuid_newtype!(MediaNodeId, "Identifies a MediaMTX media node.");
uuid_newtype!(WorkerId, "Identifies an FFmpeg worker process.");
