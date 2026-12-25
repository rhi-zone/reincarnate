using System;
using System.Collections.Generic;

// ---- shared by every emitted program
class SourceError(string message) { public readonly string Message = message; }
class Raised(SourceError value) : Exception(value.Message) { public readonly SourceError Value = value; }
readonly struct Undefined;
union NumberOrString(double, string);
union NumberOrStringOrUndefined(double, string, Undefined);

// ---- host interface: only scalars and strings cross it
interface ITextOutput { void AppendText(string text); void AppendLink(string label, int eventId); }

class Runtime(ITextOutput text)
{
    public NumberOrString Gold = 0.0;
    public readonly List<string> Bag = ["rope"];
    public readonly List<Action<Runtime>> Callbacks = [];
    public readonly ITextOutput Text = text;
}

static class GameMaker
{
    static SourceError IndexError(int index, int length) => new($"index {index} out of range [{length}]");

    public static double Total(List<double> prices, int n)
    {
        var sum = 0.0;
        for (var i = 0; i < n; i++)
            sum += (uint)i < (uint)prices.Count ? prices[i] : throw new Raised(IndexError(i, prices.Count));
        return sum;
    }

    public static double SafeTotal(List<double> prices, int n)
    {
        var seen = 0.0;
        try
        {
            var first = Total(prices, 1);
            seen = 1.0;
            return first + Total(prices, n);
        }
        catch (Raised)
        {
            return -seen;
        }
    }

    public static void SetExtending(List<double> a, int i, double v, double fill)
    {
        if (i < 0) throw new Raised(IndexError(i, a.Count));
        while (a.Count <= i) a.Add(fill);
        a[i] = v;
    }
}

class Actor { public int Hp = 10; public virtual void Hit(int n) { Hp -= n; } }
class Boss : Actor
{
    public int Armor = 2;
    public override void Hit(int n) { base.Hit(n - Armor); }
}

static class Flash
{
    static SourceError RangeError(int index, int length) => new($"Error #1125: The index {index} is out of range {length}.");
    static SourceError NullError() => new("Error #1009: Cannot access a property or method of a null object reference.");

    public static int Strike(List<Actor> party, int i, Actor? target)
    {
        var boss = target as Boss;
        ((uint)i < (uint)party.Count ? party[i] : throw new Raised(RangeError(i, party.Count))).Hit(3);
        return (boss ?? throw new Raised(NullError())).Hp;
    }
}

static class SugarCube
{
    static string StringFrom(NumberOrStringOrUndefined v) => v switch
    {
        double d => d.ToString(),
        string s => s,
        Undefined => "undefined",
    };

    public static void PassageShop(Runtime rt)
    {
        NumberOrString gold = rt.Gold;
        rt.Gold = gold switch { string s => s + "5", double d => d + 5.0 };
        rt.Text.AppendText("You have ");
        rt.Text.AppendText(StringFrom(rt.Gold switch { double d => d, string s => s }));
        rt.Text.AppendText(" gold and ");
        rt.Text.AppendText(StringFrom(1 < rt.Bag.Count ? rt.Bag[1] : new Undefined()));
    }
}

static class Harlowe
{
    static SourceError PositionError(int position, int length) => new($"no position {position} in {length} values");

    static void Link(Runtime rt, string label, Action<Runtime> onClick)
    {
        rt.Text.AppendLink(label, rt.Callbacks.Count);
        rt.Callbacks.Add(onClick);
    }

    public static void PassageDoor(Runtime rt)
    {
        List<string> rooms = ["hall", "attic"];
        var n = 0;
        Link(rt, "more", rt =>
        {
            n = n + 1;
            var i = n - 1;
            rt.Text.AppendText((uint)i < (uint)rooms.Count ? rooms[i] : throw new Raised(PositionError(n, rooms.Count)));
        });
    }
}

// ---- generator: the shared state machine, since an iterator block returns no value and receives none
class Patrol(int steps)
{
    int state; int i;
    public int Yielded; public string? Returned;
    public bool Resume()
    {
        switch (state)
        {
            case 0: i = 0; break;
            case 1: i++; break;
            default: return false;
        }
        if (i < steps) { Yielded = i; state = 1; return true; }
        Returned = "home"; state = 2; return false;
    }
}

class LogOutput : ITextOutput
{
    public void AppendText(string text) => Console.WriteLine(text);
    public void AppendLink(string label, int eventId) => Console.WriteLine($"[{label}#{eventId}]");
}

static class Program
{
    static void Attempt(Action f) { try { f(); } catch (Raised e) { Console.WriteLine("raised " + e.Value.Message); } }
    static void Main()
    {
        List<double> prices = [1, 2];
        // `+ 0.0`: .NET prints -0 as `-0`, JavaScript as `0`.
        Console.WriteLine($"{GameMaker.SafeTotal(prices, 2)} {GameMaker.SafeTotal(prices, 3)} {GameMaker.SafeTotal([], 0) + 0.0}");
        GameMaker.SetExtending(prices, 4, 9, 0); Console.WriteLine(string.Join(",", prices));
        Attempt(() => GameMaker.Total(prices, 6));
        var boss = new Boss(); List<Actor> party = [new Actor(), boss];
        Console.WriteLine($"{Flash.Strike(party, 1, boss)} {boss.Hp}");
        Attempt(() => Flash.Strike(party, 2, boss));
        Attempt(() => Flash.Strike(party, 0, new Actor()));
        Console.WriteLine(party[0].Hp);
        var a = new Runtime(new LogOutput()); var b = new Runtime(new LogOutput()); b.Gold = "x";
        SugarCube.PassageShop(a); SugarCube.PassageShop(b); Harlowe.PassageDoor(a);
        for (var i = 0; i < 3; i++) Attempt(() => { foreach (var f in a.Callbacks) f(a); });
        var co = new Patrol(2); while (co.Resume()) Console.WriteLine(co.Yielded); Console.WriteLine(co.Returned);
    }
}
