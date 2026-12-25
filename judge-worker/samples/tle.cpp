#include <iostream>
using namespace std;

int main() {
    long long a, b;
    cin >> a >> b;
    volatile long long s = 0;
    while (true) s += 1;      // 死循环，必然 TLE
    cout << a + b << "\n";
    return 0;
}
