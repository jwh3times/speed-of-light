// PROTOTYPE for #22: throwaway.
using Microsoft.UI.Xaml;

namespace SolSpikeWinUI;

public sealed partial class MainWindow : Window
{
    readonly App app;
    readonly DispatcherTimer timer = new() { Interval = TimeSpan.FromSeconds(1) };

    public MainWindow(App app)
    {
        this.app = app;
        InitializeComponent();
        AppWindow.Resize(new Windows.Graphics.SizeInt32(780, 900));
        timer.Tick += (_, _) => Render();
        timer.Start();
        Closed += (_, _) => timer.Stop();
    }

    void Render()
    {
        var (summary, json) = app.Latest;
        Updated.Text = summary;
        Status.Text = json;
    }

    void Refresh_Click(object sender, RoutedEventArgs e) => Render();

    void Root_Loaded(object sender, RoutedEventArgs e)
    {
        Render();
        app.LogReady();
    }
}
