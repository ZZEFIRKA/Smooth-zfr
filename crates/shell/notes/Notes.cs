// Smooth Notes. The vault is a directory of plain UTF-8 Markdown files.
using System;
using System.IO;
using System.Linq;
using System.Text;
using System.Text.RegularExpressions;
using System.Collections.Generic;
using System.Windows;
using System.Windows.Media;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Threading;
using System.Windows.Markup;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using Forms=System.Windows.Forms;
using Microsoft.VisualBasic.FileIO;

class Notes:Window {
    readonly bool ru;
    string T(string en,string russian){return ru?russian:en;}
    string data,root,active,folder="",baseline="";
    bool dirty,busy;
    int generation,searchGeneration;
    Grid grid=new Grid();
    ListBox folders=new ListBox(),list=new ListBox();
    TextBox search=new TextBox(),name=new TextBox(),body=new TextBox();
    TextBlock status=new TextBlock();
    StackPanel checks=new StackPanel();
    DispatcherTimer idle=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(850)};
    DispatcherTimer typing=new DispatcherTimer{Interval=TimeSpan.FromMilliseconds(160)};
    JavaScriptSerializer json=new JavaScriptSerializer();
    public class Options{
        public string Vault="";
        public double W=1050,H=680,A=210,B=300;
        public Dictionary<string,string> Colors=new Dictionary<string,string>();
    }
    Options prefs=new Options();
    class Note{public string Path,Folder,Title,First,Preview;public DateTime Created;}
    List<Note> notes=new List<Note>();
    List<string> dirs=new List<string>();
    const int Limit=2097152;
    static Brush Ink(string hex){return (Brush)new BrushConverter().ConvertFromString(hex);}
    static void Write(string path,string content,bool create){
        string tmp=path+"."+Guid.NewGuid().ToString("N")+".tmp";
        try{
            using(var f=new FileStream(tmp,FileMode.CreateNew,FileAccess.Write,FileShare.None))
            using(var w=new StreamWriter(f,new UTF8Encoding(false))){w.Write(content);w.Flush();f.Flush(true);}
            if(create)File.Move(tmp,path);else File.Replace(tmp,path,null);
        }finally{if(File.Exists(tmp))File.Delete(tmp);}
    }
    void Report(Exception ex){status.Text=ex.Message;status.ToolTip=ex.Message;}
    void Run(Action a){try{a();}catch(Exception e){Report(e);}}
    Button Btn(string label,Action run){
        var b=new Button{Content=label,Padding=new Thickness(10,6,10,6),Margin=new Thickness(2),ToolTip=label,Cursor=Cursors.Hand};
        b.Click+=(s,e)=>Run(run);return b;
    }
    static void DockTo(DockPanel p,UIElement c,Dock side){DockPanel.SetDock(c,side);p.Children.Add(c);}
    static StackPanel Row(){return new StackPanel{Orientation=Orientation.Horizontal};}
    static TextBlock Label(string s,int size,bool title){
        return new TextBlock{Text=s,FontSize=size,FontWeight=title?FontWeights.SemiBold:FontWeights.Normal,
            Foreground=Ink(title?"#FAFAFB":"#ACB4C0"),TextTrimming=TextTrimming.CharacterEllipsis,Margin=new Thickness(4,2,4,2)};
    }
    static bool Plain(string p){return (File.GetAttributes(p)&(FileAttributes.ReparsePoint|FileAttributes.Offline|FileAttributes.System))==0;}
    bool Inside(string path){
        if(!Path.GetFullPath(path).StartsWith(root.TrimEnd('\\')+"\\",StringComparison.OrdinalIgnoreCase))return false;
        for(var p=Path.GetDirectoryName(path);p!=null;p=Path.GetDirectoryName(p)){
            if(!Plain(p))return false;
            if(string.Equals(p,root,StringComparison.OrdinalIgnoreCase))return true;
        }
        return false;
    }
    static string Read(string path){
        if(!Plain(path)||new FileInfo(path).Length>Limit)throw new IOException("Unsupported file");
        using(var reader=new StreamReader(path,new UTF8Encoding(false,true),true))return reader.ReadToEnd();
    }
    static void Scan(string vault,string dir,List<Note> files,List<string> groups,int depth){
        if(depth>32||groups.Count>=3000||files.Count>=20000||!Plain(dir))return;
        string rel=dir.Substring(vault.Length).TrimStart('\\');groups.Add(rel);
        foreach(string path in Directory.EnumerateFiles(dir,"*.md")){
            if(files.Count>=20000)break;
            if(!path.EndsWith(".md",StringComparison.OrdinalIgnoreCase))continue;
            try{
                var text=Read(path);
                var all=Regex.Matches(text,@"(?m)^\s*[-*] \[[ xX]\]");
                var done=Regex.Matches(text,@"(?m)^\s*[-*] \[[xX]\]");
                files.Add(new Note{Path=path,Folder=rel,Title=Path.GetFileNameWithoutExtension(path),Created=File.GetCreationTime(path),
                    First=(text.Split(new[]{'\r','\n'},2)[0]),Preview=all.Count>0?done.Count+"/"+all.Count:""});
            }catch(IOException){}catch(UnauthorizedAccessException){}catch(DecoderFallbackException){}
        }
        foreach(string child in Directory.EnumerateDirectories(dir)){
            if(Path.GetFileName(child).StartsWith("."))continue;
            try{Scan(vault,child,files,groups,depth+1);}catch(IOException){}catch(UnauthorizedAccessException){}
        }
    }
    async void Refresh(){
        int g=++generation;string vault=root;
        var rows=new List<Note>();var groups=new List<string>();
        try{
            await Task.Run(()=>Scan(vault,vault,rows,groups,0));
            if(g!=generation)return;
            notes=rows.OrderByDescending(n=>n.Created).ToList();dirs=groups;
            busy=true;folders.Items.Clear();
            foreach(var d in groups){
                var row=Label((d==""?T("Inbox","Входящие"):d)+"   "+notes.Count(n=>n.Folder==d),13,false);
                string color;
                if(prefs.Colors.TryGetValue(vault+"|"+d,out color)&&Regex.IsMatch(color,@"^#[0-9A-Fa-f]{6}$"))row.Foreground=Ink(color);
                folders.Items.Add(new ListBoxItem{Content=row,Tag=d,ToolTip=d});
            }
            folders.SelectedIndex=dirs.IndexOf(folder);busy=false;Filter();
        }catch(Exception e){busy=false;Report(e);}
    }
    async void Filter(){
        var turn=++searchGeneration;
        var q=search.Text.Trim();
        var rows=notes;
        if(q.Length>0){
            rows=await Task.Run(()=>rows.Where(n=>{
                if(turn!=searchGeneration)return false;
                if(n.Title.IndexOf(q,StringComparison.CurrentCultureIgnoreCase)>=0||n.Folder.IndexOf(q,StringComparison.CurrentCultureIgnoreCase)>=0)return true;
                try{return Read(n.Path).IndexOf(q,StringComparison.CurrentCultureIgnoreCase)>=0;}catch(Exception){return false;}
            }).ToList());
            if(turn!=searchGeneration)return;
        }
        bool was=busy;busy=true;list.Items.Clear();
        foreach(var n in rows.Where(n=>q.Length>0||n.Folder==folder)){
            var stack=new StackPanel{Margin=new Thickness(3,5,3,5)};
            stack.Children.Add(Label(n.Title,14,true));
            stack.Children.Add(Label(n.First,12,false));
            var when=n.Created.Date==DateTime.Today?n.Created.ToString("HH:mm"):n.Created.Date==DateTime.Today.AddDays(-1)?T("Yesterday","Вчера"):n.Created.ToShortDateString();
            stack.Children.Add(Label(when+"   "+n.Preview+(q==""?"":"   "+n.Folder),11,false));
            var item=new ListBoxItem{Content=stack,Tag=n.Path};
            list.Items.Add(item);if(n.Path==active)item.IsSelected=true;
        }
        busy=was;
    }
    void Checklist(){
        checks.Children.Clear();
        foreach(Match m in Regex.Matches(body.Text,@"(?m)^[ \t]*[-*] \[([ xX])\][ \t]+([^\r\n]*)").Cast<Match>().Take(40)){
            var cb=new CheckBox{Content=m.Groups[2].Value,IsChecked=m.Groups[1].Value!=" ",Foreground=Brushes.White,Margin=new Thickness(4)};
            int pos=m.Groups[1].Index;
            cb.Click+=(s,e)=>{body.Select(pos,1);body.SelectedText=cb.IsChecked==true?"x":" ";};
            checks.Children.Add(cb);
        }
    }
    void Open(string path){
        string text=path==null?"":Read(path);
        busy=true;active=path;name.Text=path==null?"":Path.GetFileNameWithoutExtension(path);
        body.Text=text;baseline=text;dirty=false;busy=false;body.IsEnabled=name.IsEnabled=path!=null;
        status.Text=path==null?root:T("Saved","Сохранено");Checklist();
    }
    string Target(string parent,string title,string ext){
        title=title.Trim();
        if(title==""||title.Length>150||title.EndsWith(".")||title.IndexOfAny(Path.GetInvalidFileNameChars())!=-1||
           Regex.IsMatch(title,@"(?i)^(con|prn|aux|nul|com\d|lpt\d)(\.|$)"))throw new IOException(T("Choose a valid name","Укажите корректное имя"));
        string path=Path.Combine(parent,title+ext);
        if(!Inside(path))throw new IOException(T("Outside the vault","Вне хранилища"));
        return path;
    }
    bool Save(){
        idle.Stop();if(!dirty||active==null)return true;
        try{
            if(!Inside(active)||Read(active)!=baseline)throw new IOException(T("Changed outside Smooth. Copy your edit before reloading.","Файл изменён извне. Скопируйте правки перед перезагрузкой."));
            string path=Target(Path.GetDirectoryName(active),name.Text,".md");
            if(Encoding.UTF8.GetByteCount(body.Text)>Limit)throw new IOException(T("Note too large","Заметка слишком большая"));
            if(!String.Equals(path,active,StringComparison.OrdinalIgnoreCase)){
                File.Move(active,path);active=path;
            }
            if(body.Text!=baseline)Write(active,body.Text,false);
            baseline=body.Text;dirty=false;status.Text=T("Saved","Сохранено");
            var item=notes.FirstOrDefault(n=>n.Path==active);
            if(item==null){Refresh();}else{
                item.First=body.Text.Split(new[]{'\r','\n'},2)[0];
                var total=Regex.Matches(body.Text,@"(?m)^\s*[-*] \[[ xX]\]").Count;
                item.Preview=total>0?Regex.Matches(body.Text,@"(?m)^\s*[-*] \[[xX]\]").Count+"/"+total:"";
                Filter();
            }
            return true;
        }catch(Exception e){Report(e);return false;}
    }
    void Create(){
        if(!Save())return;
        string path;int i=1;
        do{path=Target(Path.Combine(root,folder),T("New note","Новая заметка")+(i==1?"":" "+i),".md");i++;}while(File.Exists(path));
        Write(path,"",true);search.Clear();Open(path);Refresh();name.Focus();name.SelectAll();
    }
    void Remove(){
        if(active==null||!Save()||MessageBox.Show(this,T("Move to Recycle Bin?","В корзину?")+"\n"+name.Text,Title,MessageBoxButton.YesNo)!=MessageBoxResult.Yes)return;
        if(!Inside(active)||Read(active)!=baseline)throw new IOException(T("File changed","Файл изменился"));
        FileSystem.DeleteFile(active,UIOption.OnlyErrorDialogs,RecycleOption.SendToRecycleBin,UICancelOption.ThrowException);
        Open(null);Refresh();
    }
    void Reminder(){
        if(active==null||!Save())return;
        var raw=Microsoft.VisualBasic.Interaction.InputBox(T("Date and time","Дата и время"),Title,DateTime.Now.AddHours(1).ToString("yyyy-MM-dd HH:mm"));
        if(raw=="")return;
        var dt=DateTime.ParseExact(raw,"yyyy-MM-dd HH:mm",System.Globalization.CultureInfo.InvariantCulture);
        if(dt<=DateTime.Now)throw new IOException(T("Choose a future time","Укажите будущее время"));
        var inbox=Path.Combine(data,"calendar-inbox");Directory.CreateDirectory(inbox);
        var item=new {title="✎ "+name.Text,start=(long)(dt-new DateTime(1970,1,1)).TotalSeconds,all_day=false};
        Write(Path.Combine(inbox,Guid.NewGuid().ToString("N")+".json"),json.Serialize(item),true);
        status.Text=T("Reminder added","Напоминание добавлено");
    }
    void Choose(bool external){
        if(!Save())return;
        var vault=Path.Combine(data,"Notes");
        if(external){
            using(var dlg=new Forms.FolderBrowserDialog{Description=T("Choose or create a vault","Выберите или создайте хранилище"),ShowNewFolderButton=true}){
                if(dlg.ShowDialog()!=Forms.DialogResult.OK)return;vault=dlg.SelectedPath;
            }
        }else Directory.CreateDirectory(vault);
        if(!Plain(vault)||vault.StartsWith(@"\\")||vault==Path.GetPathRoot(vault))throw new IOException(T("Choose a local folder","Выберите локальную папку"));
        root=prefs.Vault=vault;folder="";search.Clear();Open(null);Persist();Refresh();
    }
    void Persist(){
        if(IsLoaded){
            prefs.A=grid.ColumnDefinitions[0].ActualWidth;prefs.B=grid.ColumnDefinitions[2].ActualWidth;
            prefs.W=RestoreBounds.Width;prefs.H=RestoreBounds.Height;
        }
        var path=Path.Combine(data,"notes-settings.json");
        Write(path,json.Serialize(prefs),!File.Exists(path));
    }
    void MainPanel(){
        Resources=(ResourceDictionary)XamlReader.Parse(@"<ResourceDictionary xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>
         <Style TargetType='Button'><Setter Property='Foreground' Value='White'/><Setter Property='Background' Value='#30343B'/><Setter Property='Template'><Setter.Value><ControlTemplate TargetType='Button'><Border Background='{TemplateBinding Background}' CornerRadius='8' Padding='{TemplateBinding Padding}'><ContentPresenter HorizontalAlignment='Center' VerticalAlignment='Center'/></Border></ControlTemplate></Setter.Value></Setter><Style.Triggers><Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='#475D85'/></Trigger></Style.Triggers></Style>
         <Style TargetType='TextBox'><Setter Property='Foreground' Value='White'/><Setter Property='CaretBrush' Value='White'/><Setter Property='Padding' Value='10,8'/><Setter Property='Background' Value='#21242A'/><Setter Property='BorderThickness' Value='0'/></Style>
         <Style TargetType='ListBox'><Setter Property='ScrollViewer.HorizontalScrollBarVisibility' Value='Disabled'/><Setter Property='Background' Value='Transparent'/><Setter Property='BorderThickness' Value='0'/></Style>
         <Style TargetType='ListBoxItem'><Setter Property='Background' Value='Transparent'/><Setter Property='Template'><Setter.Value><ControlTemplate TargetType='ListBoxItem'><Border CornerRadius='8' Background='{TemplateBinding Background}' Margin='1' Padding='4'><ContentPresenter/></Border></ControlTemplate></Setter.Value></Setter><Style.Triggers><Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='#272D36'/></Trigger><Trigger Property='IsSelected' Value='True'><Setter Property='Background' Value='#304667'/></Trigger></Style.Triggers></Style>
         </ResourceDictionary>");
        Background=Ink("#14171C");Foreground=Brushes.White;FontFamily=new FontFamily("Segoe UI");FontSize=13;
        MinWidth=890;MinHeight=440;Width=Math.Max(MinWidth,Math.Min(prefs.W,SystemParameters.WorkArea.Width));Height=Math.Max(MinHeight,Math.Min(prefs.H,SystemParameters.WorkArea.Height));
        WindowStartupLocation=WindowStartupLocation.CenterScreen;grid.Margin=new Thickness(10);Content=grid;
        DockPanel a=new DockPanel{Margin=new Thickness(6)},b=new DockPanel{Margin=new Thickness(6)},c=new DockPanel{Margin=new Thickness(8)};
        foreach(var width in new[]{Math.Max(150,Math.Min(Width*.3,prefs.A)),4,Math.Max(190,Math.Min(Width*.35,prefs.B)),4,-1}){
            grid.ColumnDefinitions.Add(new ColumnDefinition{Width=width<0?new GridLength(1,GridUnitType.Star):new GridLength(width),MinWidth=width<0?410:width==4?4:140});
        }
        foreach(int i in new[]{1,3}){
            var split=new GridSplitter{HorizontalAlignment=HorizontalAlignment.Stretch,Background=Ink("#282C33")};Grid.SetColumn(split,i);grid.Children.Add(split);
        }
        Grid.SetColumn(b,2);Grid.SetColumn(c,4);grid.Children.Add(a);grid.Children.Add(b);grid.Children.Add(c);
        DockTo(a,Label(T("Notes","Заметки"),22,true),Dock.Top);
        DockTo(a,Btn(T("Local notes","Локальные заметки"),()=>Choose(false)),Dock.Bottom);
        DockTo(a,Btn(T("Link vault…","Хранилище…"),()=>Choose(true)),Dock.Bottom);
        DockTo(a,Btn(T("Folder colour","Цвет папки"),()=>{
            using(var dlg=new Forms.ColorDialog()){
                if(dlg.ShowDialog()==Forms.DialogResult.OK){
                    prefs.Colors[root+"|"+folder]="#"+(dlg.Color.ToArgb()&0xffffff).ToString("X6");Persist();Refresh();
                }
            }
        }),Dock.Bottom);
        DockTo(a,Btn(T("+ Folder","+ Папка"),()=>{
            if(!Save())return;
            var text=Microsoft.VisualBasic.Interaction.InputBox(T("Folder name","Имя папки"),Title,"");
            if(text=="")return;
            Directory.CreateDirectory(Target(root,text,""));folder=text.Trim();Refresh();
        }),Dock.Bottom);
        a.Children.Add(folders);
        var find=new DockPanel{Margin=new Thickness(0,0,0,8)};
        DockTo(find,Btn("+",Create),Dock.Right);find.Children.Add(search);
        search.ToolTip=T("Search all notes","Поиск по всем заметкам");DockTo(b,find,Dock.Top);
        DockTo(b,Label((string)search.ToolTip,12,false),Dock.Top);b.Children.Add(list);
        name.FontSize=20;name.FontWeight=FontWeights.SemiBold;name.Margin=new Thickness(0,0,0,6);DockTo(c,name,Dock.Top);
        status.TextTrimming=TextTrimming.CharacterEllipsis;status.Foreground=Ink("#AEB7CA");status.Margin=new Thickness(4);DockTo(c,status,Dock.Bottom);
        var tools=new WrapPanel{Margin=new Thickness(0,6,0,0)};
        tools.Children.Add(Btn(T("Checklist","Чеклист"),()=>{
            if(active==null)return;body.Focus();int at=body.SelectionStart;
            var add=(at==0||body.Text[at-1]=='\n'?"":"\r\n")+"- [ ] ";body.SelectedText=add;body.CaretIndex=at+add.Length;
        }));
        tools.Children.Add(Btn(T("Remind me","Напомнить"),Reminder));
        tools.Children.Add(Btn(T("Copy","Копировать"),()=>{if(active!=null)Clipboard.SetText(body.Text);}));
        tools.Children.Add(Btn(T("Delete","Удалить"),Remove));DockTo(c,tools,Dock.Bottom);
        DockTo(c,new ScrollViewer{MaxHeight=128,Content=checks,VerticalScrollBarVisibility=ScrollBarVisibility.Auto},Dock.Bottom);
        body.AcceptsReturn=true;body.AcceptsTab=true;body.FontSize=15;body.TextWrapping=TextWrapping.Wrap;body.VerticalScrollBarVisibility=ScrollBarVisibility.Auto;c.Children.Add(body);
        folders.SelectionChanged+=(s,e)=>Run(()=>{
            var row=folders.SelectedItem as ListBoxItem;if(busy||row==null||!Save())return;
            folder=(string)row.Tag;search.Clear();Open(null);Filter();
        });
        list.SelectionChanged+=(s,e)=>Run(()=>{
            var row=list.SelectedItem as ListBoxItem;
            if(!busy&&row!=null&&Save()){Open((string)row.Tag);busy=true;list.SelectedItem=list.Items.Cast<ListBoxItem>().FirstOrDefault(n=>(string)n.Tag==active);busy=false;}
        });
        idle.Tick+=(s,e)=>Save();
        typing.Tick+=(s,e)=>{typing.Stop();Filter();};
        search.TextChanged+=(s,e)=>{typing.Stop();typing.Start();};
        TextChangedEventHandler change=(s,e)=>{if(!busy&&active!=null){dirty=true;status.Text="…";idle.Stop();idle.Start();}};
        body.TextChanged+=change;name.TextChanged+=change;
        body.TextChanged+=(s,e)=>{if(!busy)Checklist();};
        PreviewKeyDown+=(s,e)=>Run(()=>{
            if(e.Key==Key.F5){
                if(!dirty||MessageBox.Show(this,T("Discard changes and reload?","Сбросить изменения?"),Title,MessageBoxButton.YesNo)==MessageBoxResult.Yes){Open(active);Refresh();}
            }
            if(Keyboard.Modifiers!=ModifierKeys.Control)return;
            switch(e.Key){case Key.S:Save();break;case Key.N:Create();break;case Key.F:search.Focus();search.SelectAll();break;default:return;}e.Handled=true;
        });
        Activated+=(s,e)=>Run(()=>{if(!dirty&&root!=null){if(active!=null&&File.Exists(active)&&Read(active)!=baseline)Open(active);Refresh();}});
        Closing+=(s,e)=>{if(!Save())e.Cancel=true;else Run(Persist);};
    }
    public Notes(string dir,bool russian,bool settings,bool test){
        data=dir;ru=russian;Title="Smooth · "+T("Notes","Заметки");
        var path=Path.Combine(data,"notes-settings.json");
        if(File.Exists(path))prefs=json.Deserialize<Options>(File.ReadAllText(path));
        MainPanel();Open(null);
        Loaded+=(s,e)=>Run(()=>{
            if(test){if(Directory.Exists(Path.Combine(data,"Notes")))Environment.Exit(5);Choose(false);Create();name.Text="Test";body.Text="- [x] first\r\n- [ ] second";if(!Save()||checks.Children.Count!=2||Read(active)!=body.Text)Environment.Exit(4);Close();return;}
            if(settings||String.IsNullOrEmpty(prefs.Vault)||!Directory.Exists(prefs.Vault)){
                var answer=MessageBox.Show(this,T("Link an Obsidian vault? Choose No for local notes.","Подключить хранилище Obsidian? Выберите «Нет» для локальных заметок."),Title,MessageBoxButton.YesNoCancel);
                if(answer!=MessageBoxResult.Cancel)Choose(answer==MessageBoxResult.Yes);
                if(root==null)Close();
            }else{root=prefs.Vault;Open(null);Refresh();}
        });
    }
    [STAThread] static int Main(string[] args){
        if(args.Length<3)return 1;
        bool test=args[2]=="--test";bool first;
        using(var mutex=new System.Threading.Mutex(true,test?"Local\\SmoothNotes.Test":"Local\\SmoothNotes",out first)){
            if(!first){foreach(var p in System.Diagnostics.Process.GetProcessesByName(System.Diagnostics.Process.GetCurrentProcess().ProcessName)){
                if(p.MainWindowHandle!=IntPtr.Zero){ShowWindow(p.MainWindowHandle,9);SetForegroundWindow(p.MainWindowHandle);break;}
            }return 0;}
            try{
                var app=new Application();var win=new Notes(args[0],args[1]=="ru",args[2]=="--choose",test);
                app.Run(win);return 0;
            }catch(Exception e){if(!test)MessageBox.Show(e.Message,"Smooth Notes");return 2;}
        }
    }
    [System.Runtime.InteropServices.DllImport("user32.dll")]static extern bool SetForegroundWindow(IntPtr h);
    [System.Runtime.InteropServices.DllImport("user32.dll")]static extern bool ShowWindow(IntPtr h,int cmd);
}
