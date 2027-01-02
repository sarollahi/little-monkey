package shop.core;

public class Cart {
    public static int total(int... prices) {
        int total = 0;
        for (int price : prices) total += price;
        return total;
    }

    public static int first(int... prices) {
        if (prices.length == 0) throw new IllegalStateException("no money", new RuntimeException("empty"));
        return prices[0];
    }
}
