//! Pure predicates for the one-time startup default of an explicit install.
//! No files, registry, processes, current profile, or updater access here.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Evidence {Absent,Present,Unknown}
use self::Evidence::*;

pub(super) fn file_evidence<T>(result:std::io::Result<T>)->Evidence {
    match result {
        Ok(_)=>Present,
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Absent,
        Err(_)=>Unknown,
    }
}

/// Win32 status, not HRESULT: ERROR_SUCCESS / ERROR_MORE_DATA indicate
/// presence; ERROR_FILE_NOT_FOUND / ERROR_PATH_NOT_FOUND are the only
/// known missing outcomes. All other errors fail closed.
pub(super) fn registry_evidence(status:u32)->Evidence {
    match status {0|234=>Present,2|3=>Absent,_=>Unknown}
}

#[derive(Clone,Copy)]
pub(super) struct Initial {
    pub explicit_standard:bool,
    pub exe:Evidence,
    pub old_link:Evidence,
    pub prior_profile:Evidence,
    pub uninstall:Evidence,
    pub run:Evidence,
    pub approval:Evidence,
}

pub(super) fn first(p:Initial)->bool {
    p.explicit_standard&&[p.exe,p.old_link,p.prior_profile,p.uninstall,p.run,p.approval]
        .iter().all(|e|*e==Absent)
}

#[derive(Clone,Copy)]
pub(super) struct Final {
    pub installed_regular:bool,
    pub profile:Evidence,
    pub run:Evidence,
    pub approval:Evidence,
}
pub(super) fn enable(proved_first:bool,p:Final)->bool {
    proved_first&&p.installed_regular&&[p.profile,p.run,p.approval].iter().all(|e|*e==Absent)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FRESH:Initial=Initial{explicit_standard:true,exe:Absent,old_link:Absent,prior_profile:Absent,
        uninstall:Absent,run:Absent,approval:Absent};
    const CLEAR:Final=Final{installed_regular:true,profile:Absent,run:Absent,approval:Absent};

    #[test]
    fn genuine_missing_is_not_denied_or_malformed() {
        use std::io::{Error,ErrorKind};
        assert_eq!(file_evidence(Ok(())),Present);
        assert_eq!(file_evidence::<()>(Err(Error::from(ErrorKind::NotFound))),Absent);
        for kind in [ErrorKind::PermissionDenied,ErrorKind::InvalidData,ErrorKind::Other] {
            assert_eq!(file_evidence::<()>(Err(Error::from(kind))),Unknown);
        }
        for status in [0,234] {assert_eq!(registry_evidence(status),Present);}
        for status in [2,3] {assert_eq!(registry_evidence(status),Absent);}
        for status in [5,13,50,87,1018,1630] {assert_eq!(registry_evidence(status),Unknown);}
    }
    #[test]
    fn only_a_proved_first_install_can_create_the_new_default() {
        assert!(first(FRESH));assert!(!first(Initial{explicit_standard:false,..FRESH}));
        for state in [Present,Unknown] {
            for previous in [Initial{exe:state,..FRESH},Initial{old_link:state,..FRESH},
                Initial{prior_profile:state,..FRESH},Initial{uninstall:state,..FRESH},
                Initial{run:state,..FRESH},Initial{approval:state,..FRESH}] {
                assert!(!first(previous));
            }
        }
        // Previous portable use/opt-out removed both named values. Nothing
        // should silently recreate Run because the old profile survives.
        let opted_out=Initial{prior_profile:Present,run:Absent,approval:Absent,..FRESH};
        assert!(!first(opted_out));
    }
    #[test]
    fn changed_state_or_lost_installed_file_revokes_new_default() {
        assert!(enable(true,CLEAR));assert!(!enable(false,CLEAR));
        assert!(!enable(true,Final{installed_regular:false,..CLEAR}));
        for state in [Present,Unknown] {
            for changed in [Final{profile:state,..CLEAR},Final{run:state,..CLEAR},Final{approval:state,..CLEAR}] {
                assert!(!enable(true,changed));
            }
        }
    }
}
