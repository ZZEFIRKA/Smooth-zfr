//! Build flavor is a compile-time identity, not a filename/OS guess.
//! Alternative artifacts stay diagnostic-only until native platform acceptance.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum BuildFlavor { Win11X64, Win10X64Review, Unsupported }
impl BuildFlavor{
    pub const fn from_facts(x64:bool,win10:bool)->Self{
        match (x64,win10){
            (true,false)=>Self::Win11X64,
            (true,true)=>Self::Win10X64Review,
            (false,_)=>Self::Unsupported,
        }
    }
    pub const fn asset(self)->&'static str{match self{
        Self::Win11X64=>"smooth.exe",
        Self::Win10X64Review=>"smooth-win10.exe",
        Self::Unsupported=>"",
    }}
    pub const fn receipt(self)->&'static str{match self{
        Self::Win11X64=>"smooth-platform-v1 win11-x64",
        Self::Win10X64Review=>"smooth-platform-v1 win10-x64-review",
        Self::Unsupported=>"smooth-platform-v1 unsupported",
    }}
    pub const fn machine(self)->Option<u16>{match self{
        Self::Win11X64|Self::Win10X64Review=>Some(0x8664),
        Self::Unsupported=>None,
    }}
    pub const fn review_only(self)->bool{!matches!(self,Self::Win11X64)}
    pub fn matches_receipt(self,actual:Option<&str>)->bool{
        self.machine().is_some()&&actual==Some(self.receipt())
    }
    /// The one ordinary runtime must itself be native AMD64, not an x64
    /// process emulated by a different native architecture.
    pub fn native_standard_arch(self,process_machine:u16,native_machine:u16)->bool{
        self==Self::Win11X64&&process_machine==0&&native_machine==0x8664
    }
    pub fn native_review_os(self,build:u32,client:bool,process_machine:u16,native_machine:u16)->bool{
        self==Self::Win10X64Review&&client&&build==19045&&process_machine==0&&native_machine==0x8664
    }
    /// Review binaries must never enter normal shell/profile/installer or
    /// update dispatch. The caller separately verifies the isolated fixture.
    pub fn diagnostic_render(self,args:&[String],test_mode:bool)->bool{
        self==Self::Win10X64Review
            &&test_mode&&args.len()==3&&args[0]=="--render"&&args[1]=="start"
    }
}
pub const FLAVOR:BuildFlavor=BuildFlavor::from_facts(cfg!(target_arch="x86_64"),cfg!(feature="win10-review"));

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn exact_same_architecture_flavors_do_not_share_an_asset_or_receipt(){
        let a=BuildFlavor::from_facts(true,false);
        let b=BuildFlavor::from_facts(true,true);
        assert_eq!(a.machine(),b.machine());
        assert_ne!(a.receipt(),b.receipt());
        assert!(a.matches_receipt(Some(a.receipt()))&&!a.matches_receipt(Some(b.receipt())));
        assert!(!a.matches_receipt(None));
        assert_ne!(a.asset(),b.asset());
        assert!(!a.review_only()&&b.review_only());
        for v in [BuildFlavor::from_facts(false,false),BuildFlavor::from_facts(false,true)]{
            assert_eq!(v,BuildFlavor::Unsupported);
            assert!(v.review_only()&&v.machine().is_none()&&v.asset().is_empty());
            assert!(!v.matches_receipt(Some(v.receipt())));
        }
        assert!(a.native_standard_arch(0,0x8664));
        assert!(!b.native_standard_arch(0,0x8664));
        for (process,native) in [(0,0),(0,0x014c),(0x014c,0x8664),(0x8664,0xaa64),(0,0xaa64)]{
            assert!(!a.native_standard_arch(process,native));
        }
    }
    #[test]
    fn only_a_matching_native_client_review_build_may_render_a_smoke_fixture(){
        let win10=BuildFlavor::Win10X64Review;
        assert!(win10.native_review_os(19045,true,0,0x8664));
        for (build,client,emulated,machine) in [
            (19041,true,0,0x8664),(22000,true,0,0x8664),(19045,false,0,0x8664),
            (19045,true,0x8664,0xaa64),(19045,true,0,0xaa64),
        ]{assert!(!win10.native_review_os(build,client,emulated,machine));}
        assert!(!BuildFlavor::Unsupported.native_review_os(19045,true,0,0x8664));
    }
    #[test]
    fn review_render_is_only_the_explicit_synthetic_start_fixture(){
        let args=|v:&[&str]|v.iter().map(|s|s.to_string()).collect::<Vec<_>>();
        let f=BuildFlavor::Win10X64Review;
        let good=args(&["--render","start","start.png"]);
        assert!(f.diagnostic_render(&good,true));
        assert!(!BuildFlavor::Unsupported.diagnostic_render(&good,true));
        assert!(!BuildFlavor::Win11X64.diagnostic_render(&good,true));
        assert!(!f.diagnostic_render(&good,false));
        for bad in [args(&[]),args(&["--install"]),args(&["--uninstall"]),args(&["--quit"]),
            args(&["--try"]),args(&["--handover","1","2","1.9.0"]),
            args(&["--render","start","start.png","private"]),args(&["--render","music","p.png"])]{
            assert!(!f.diagnostic_render(&bad,true));
        }
    }
}
